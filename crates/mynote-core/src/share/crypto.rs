//! Pure Sans-I/O cryptographic primitives for `mynote-share:v1`:
//! - HMAC-SHA256 (`sha2::Sha256`, RFC 4231)
//! - PBKDF2-HMAC-SHA256 (RFC 6070 / OWASP `600_000..=2_000_000` iterations)
//! - FIPS 197 AES-256 + NIST SP 800-38D AES-256-GCM (constant-time 16-byte tag check)
//! - Hybrid double-key derivation (`HKDF-SHA256` / `PBKDF2 -> HKDF-SHA256`)

use crate::error::{CoreError, ErrorCode};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub const SHARE_AAD_TAG: &str = "mynote-share:v1";
pub const DEFAULT_PBKDF2_ITERATIONS: u32 = 600_000;
pub const MIN_PBKDF2_ITERATIONS: u32 = 600_000;
pub const MAX_PBKDF2_ITERATIONS: u32 = 2_000_000;

const HKDF_INFO_DEK: &[u8] = b"mynote-share-v1:dek";
const HKDF_INFO_FETCH_AUTH: &[u8] = b"mynote-share-v1:fetch-auth";

const AES_SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76, 0xca,
    0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0, 0xb7, 0xfd,
    0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15, 0x04, 0xc7, 0x23,
    0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75, 0x09, 0x83, 0x2c, 0x1a,
    0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84, 0x53, 0xd1, 0x00, 0xed, 0x20,
    0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf, 0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d,
    0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8, 0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38,
    0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2, 0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17,
    0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73, 0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46,
    0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb, 0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3,
    0xac, 0x62, 0x91, 0x95, 0xe4, 0x79, 0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4,
    0xea, 0x65, 0x7a, 0xae, 0x08, 0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f,
    0x4b, 0xbd, 0x8b, 0x8a, 0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86,
    0xc1, 0x1d, 0x9e, 0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55,
    0x28, 0xdf, 0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb,
    0x16,
];

const RCON: [u8; 7] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40];

/// Derived keys for a `mynote-share:v1` share envelope.
pub struct DerivedShareKeys {
    pub dek: Zeroizing<[u8; 32]>,
    pub fetch_auth_key: Zeroizing<[u8; 32]>,
    pub fetch_auth_sha256_hex: String,
    pub kdf_iterations: u32,
}

/// Constant-time slice equality check.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Lowercase hexadecimal encoder.
pub fn hex_encode_lower(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0f) as usize] as char);
    }
    out
}

/// SHA-256 digest of `data`.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// RFC 4231 HMAC-SHA256.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k_block = Zeroizing::new([0u8; 64]);
    if key.len() > 64 {
        let h = sha256_bytes(key);
        k_block[..32].copy_from_slice(&h);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = Zeroizing::new([0x36u8; 64]);
    let mut opad = Zeroizing::new([0x5cu8; 64]);
    for i in 0..64 {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(*ipad);
    inner.update(data);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(*opad);
    outer.update(inner_digest);
    let outer_digest = outer.finalize();

    let mut out = [0u8; 32];
    out.copy_from_slice(&outer_digest);
    out
}

/// RFC 6070 PBKDF2-HMAC-SHA256.
pub fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    let iters = iterations.max(1);
    let mut block_idx = 1u32;
    let mut written = 0usize;
    let mut first_input = Zeroizing::new(Vec::with_capacity(salt.len() + 4));

    while written < out.len() {
        first_input.clear();
        first_input.extend_from_slice(salt);
        first_input.extend_from_slice(&block_idx.to_be_bytes());

        let mut u = Zeroizing::new(hmac_sha256(password, &first_input));
        let mut t = Zeroizing::new(*u);

        for _ in 1..iters {
            let next = hmac_sha256(password, &*u);
            *u = next;
            for j in 0..32 {
                t[j] ^= u[j];
            }
        }

        let take = (out.len() - written).min(32);
        out[written..written + take].copy_from_slice(&t[..take]);
        written += take;
        block_idx = block_idx.wrapping_add(1);
    }
}

/// Derive `DEK` and `fetch_auth_key` from the URL `#fragment` `master_key` and optional password.
///
/// - `password == None`: `root_seed = HKDF-Extract(salt, master_key)` (fast zero-knowledge link).
/// - `password == Some(pwd)`: `root_seed = PBKDF2-HMAC-SHA256(master_key || pwd, salt, iterations)`.
pub fn derive_share_keys(
    master_key: &[u8; 32],
    password: Option<&str>,
    kdf_salt: &[u8; 16],
    iterations: u32,
) -> Result<DerivedShareKeys, CoreError> {
    let mut dek = Zeroizing::new([0u8; 32]);
    let mut fetch_auth_key = Zeroizing::new([0u8; 32]);

    let (hk, eff_iters) = match password {
        None => {
            let hk = Hkdf::<Sha256>::new(Some(kdf_salt), master_key);
            (hk, 0)
        }
        Some(pwd) => {
            if pwd.trim().is_empty() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "share password cannot be empty",
                    "Provide a non-empty password or switch protection mode to secret_link",
                ));
            }
            if !(MIN_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&iterations) {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "pbkdf2 iterations ({iterations}) must be within {MIN_PBKDF2_ITERATIONS}..={MAX_PBKDF2_ITERATIONS}"
                    ),
                    "Use default 600000 iterations",
                ));
            }
            let mut ikm = Zeroizing::new(Vec::with_capacity(32 + pwd.len()));
            ikm.extend_from_slice(master_key);
            ikm.extend_from_slice(pwd.as_bytes());
            let mut root_seed = Zeroizing::new([0u8; 32]);
            pbkdf2_hmac_sha256(&ikm, kdf_salt, iterations, &mut *root_seed);
            // Match WebCrypto HKDF(salt = empty, ikm = root_seed) identically (RFC 5869 Extract + Expand).
            let hk = Hkdf::<Sha256>::new(None, &*root_seed);
            (hk, iterations)
        }
    };

    hk.expand(HKDF_INFO_DEK, &mut *dek).map_err(|_| {
        CoreError::new(
            ErrorCode::IntegrityError,
            "HKDF expand failed for share DEK",
            "Retry share creation",
        )
    })?;
    hk.expand(HKDF_INFO_FETCH_AUTH, &mut *fetch_auth_key)
        .map_err(|_| {
            CoreError::new(
                ErrorCode::IntegrityError,
                "HKDF expand failed for share fetch auth key",
                "Retry share creation",
            )
        })?;

    let fetch_auth_sha256_hex = hex_encode_lower(&sha256_bytes(&*fetch_auth_key));
    Ok(DerivedShareKeys {
        dek,
        fetch_auth_key,
        fetch_auth_sha256_hex,
        kdf_iterations: eff_iters,
    })
}

#[inline]
fn xtime(x: u8) -> u8 {
    let shifted = x << 1;
    if (x & 0x80) != 0 {
        shifted ^ 0x1b
    } else {
        shifted
    }
}

fn expand_aes256_key(key: &[u8; 32]) -> Zeroizing<[u32; 60]> {
    let mut w = Zeroizing::new([0u32; 60]);
    for i in 0..8 {
        w[i] = u32::from_be_bytes([key[i * 4], key[i * 4 + 1], key[i * 4 + 2], key[i * 4 + 3]]);
    }
    for i in 8..60 {
        let mut temp = w[i - 1];
        if i % 8 == 0 {
            temp = temp.rotate_left(8);
            let b = temp.to_be_bytes();
            temp = u32::from_be_bytes([
                AES_SBOX[b[0] as usize],
                AES_SBOX[b[1] as usize],
                AES_SBOX[b[2] as usize],
                AES_SBOX[b[3] as usize],
            ]) ^ (u32::from(RCON[(i / 8) - 1]) << 24);
        } else if i % 8 == 4 {
            let b = temp.to_be_bytes();
            temp = u32::from_be_bytes([
                AES_SBOX[b[0] as usize],
                AES_SBOX[b[1] as usize],
                AES_SBOX[b[2] as usize],
                AES_SBOX[b[3] as usize],
            ]);
        }
        w[i] = w[i - 8] ^ temp;
    }
    w
}

#[inline]
fn add_round_key(state: &mut [u8; 16], rk: &[u32]) {
    for (col, &rk_word) in rk.iter().enumerate().take(4) {
        let word = rk_word.to_be_bytes();
        let base = col * 4;
        state[base] ^= word[0];
        state[base + 1] ^= word[1];
        state[base + 2] ^= word[2];
        state[base + 3] ^= word[3];
    }
}

fn aes256_encrypt_block(round_keys: &[u32; 60], input: [u8; 16]) -> [u8; 16] {
    let mut s = input;
    add_round_key(&mut s, &round_keys[0..4]);

    for round in 1..14 {
        // SubBytes
        for b in &mut s {
            *b = AES_SBOX[*b as usize];
        }
        // ShiftRows (column-major layout)
        let t = s;
        s[1] = t[5];
        s[5] = t[9];
        s[9] = t[13];
        s[13] = t[1];

        s[2] = t[10];
        s[6] = t[14];
        s[10] = t[2];
        s[14] = t[6];

        s[3] = t[15];
        s[7] = t[3];
        s[11] = t[7];
        s[15] = t[11];

        // MixColumns
        for col in 0..4 {
            let base = col * 4;
            let a0 = s[base];
            let a1 = s[base + 1];
            let a2 = s[base + 2];
            let a3 = s[base + 3];
            let sum = a0 ^ a1 ^ a2 ^ a3;
            s[base] ^= sum ^ xtime(a0 ^ a1);
            s[base + 1] ^= sum ^ xtime(a1 ^ a2);
            s[base + 2] ^= sum ^ xtime(a2 ^ a3);
            s[base + 3] ^= sum ^ xtime(a3 ^ a0);
        }

        add_round_key(&mut s, &round_keys[round * 4..round * 4 + 4]);
    }

    // Final round (no MixColumns)
    for b in &mut s {
        *b = AES_SBOX[*b as usize];
    }
    let t = s;
    s[1] = t[5];
    s[5] = t[9];
    s[9] = t[13];
    s[13] = t[1];

    s[2] = t[10];
    s[6] = t[14];
    s[10] = t[2];
    s[14] = t[6];

    s[3] = t[15];
    s[7] = t[3];
    s[11] = t[7];
    s[15] = t[11];

    add_round_key(&mut s, &round_keys[56..60]);
    s
}

/// GF(2^128) multiplication for NIST SP 800-38D GHASH (`R = 0xe1 || 0^120`).
fn gf128_mul(x: u128, y: u128) -> u128 {
    let mut z = 0u128;
    let mut v = y;
    for i in 0..128 {
        if ((x >> (127 - i)) & 1) != 0 {
            z ^= v;
        }
        let lsb = v & 1;
        v >>= 1;
        if lsb != 0 {
            v ^= 0xe100_0000_0000_0000_0000_0000_0000_0000u128;
        }
    }
    z
}

fn ghash(h: u128, aad: &[u8], ct: &[u8]) -> u128 {
    let mut y = 0u128;

    let mut feed_chunks = |data: &[u8]| {
        let mut iter = data.chunks_exact(16);
        for chunk in &mut iter {
            let mut blk = [0u8; 16];
            blk.copy_from_slice(chunk);
            y ^= u128::from_be_bytes(blk);
            y = gf128_mul(y, h);
        }
        let rem = iter.remainder();
        if !rem.is_empty() {
            let mut blk = [0u8; 16];
            blk[..rem.len()].copy_from_slice(rem);
            y ^= u128::from_be_bytes(blk);
            y = gf128_mul(y, h);
        }
    };

    feed_chunks(aad);
    feed_chunks(ct);

    let mut len_blk = [0u8; 16];
    let aad_bits = (aad.len() as u64).wrapping_mul(8);
    let ct_bits = (ct.len() as u64).wrapping_mul(8);
    len_blk[..8].copy_from_slice(&aad_bits.to_be_bytes());
    len_blk[8..].copy_from_slice(&ct_bits.to_be_bytes());
    y ^= u128::from_be_bytes(len_blk);
    gf128_mul(y, h)
}

fn gctr(round_keys: &[u32; 60], iv: &[u8; 12], data: &[u8], out: &mut [u8]) {
    let mut counter_blk = [0u8; 16];
    counter_blk[..12].copy_from_slice(iv);
    let mut ctr = 2u32;

    for (chunk_in, chunk_out) in data.chunks(16).zip(out.chunks_mut(16)) {
        counter_blk[12..16].copy_from_slice(&ctr.to_be_bytes());
        let ks = aes256_encrypt_block(round_keys, counter_blk);
        for i in 0..chunk_in.len() {
            chunk_out[i] = chunk_in[i] ^ ks[i];
        }
        ctr = ctr.wrapping_add(1);
    }
}

/// Encrypt plaintext using AES-256-GCM (96-bit IV, 128-bit tag appended to ciphertext).
pub fn aes256_gcm_encrypt(key: &[u8; 32], iv: &[u8; 12], plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
    let rk = expand_aes256_key(key);
    let h = u128::from_be_bytes(aes256_encrypt_block(&rk, [0u8; 16]));

    let mut out = vec![0u8; plaintext.len() + 16];
    gctr(&rk, iv, plaintext, &mut out[..plaintext.len()]);

    let s = ghash(h, aad, &out[..plaintext.len()]);
    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(iv);
    j0[15] = 1;
    let tag_mask = u128::from_be_bytes(aes256_encrypt_block(&rk, j0));
    let tag = (s ^ tag_mask).to_be_bytes();
    out[plaintext.len()..].copy_from_slice(&tag);
    out
}

/// Decrypt ciphertext+tag using AES-256-GCM with constant-time 16-byte tag verification.
pub fn aes256_gcm_decrypt(
    key: &[u8; 32],
    iv: &[u8; 12],
    ct_and_tag: &[u8],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    if ct_and_tag.len() < 16 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            "share ciphertext shorter than 16-byte GCM tag",
            "Verify the share envelope is intact",
        ));
    }
    let ct_len = ct_and_tag.len() - 16;
    let ct = &ct_and_tag[..ct_len];
    let tag = &ct_and_tag[ct_len..];

    let rk = expand_aes256_key(key);
    let h = u128::from_be_bytes(aes256_encrypt_block(&rk, [0u8; 16]));
    let s = ghash(h, aad, ct);
    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(iv);
    j0[15] = 1;
    let tag_mask = u128::from_be_bytes(aes256_encrypt_block(&rk, j0));
    let expected_tag = (s ^ tag_mask).to_be_bytes();
    if !ct_eq(&expected_tag, tag) {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            "AES-256-GCM authentication failed (wrong key, password, or tampered metadata)",
            "Check the share URL fragment and password",
        ));
    }

    let mut pt = Zeroizing::new(vec![0u8; ct_len]);
    gctr(&rk, iv, ct, &mut pt);
    Ok(pt)
}
