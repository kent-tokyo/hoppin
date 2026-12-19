//! Decryption of password-protected `.xls` workbooks (BIFF8).
//!
//! Excel 97–2003 encrypts the `Workbook` stream with RC4, keyed per 1,024-byte
//! block of the stream ([MS-XLS] 2.2.10, [MS-OFFCRYPTO] 2.3.5 / 2.3.6). Two
//! variants exist and both are read here:
//!
//! - "RC4" (version 1.1): MD5 key derivation, Excel 97/2000 and LibreOffice.
//! - "RC4 CryptoAPI" (versions 2–4.2): SHA-1 key derivation, Excel 2002–2003
//!   and Excel 2007+ saving as `.xls`.
//!
//! Record headers, and the bodies of a few records (`BOF`, `FILEPASS`, ...),
//! are not encrypted, but they still use up keystream: the key stream follows
//! the byte position in the stream. The decrypted workbook is rebuilt in
//! memory with `FILEPASS` turned into an unknown record, so readers treat it
//! as a normal workbook.
//!
//! A workbook "protected" with Excel's default password `VelvetSweatshop`
//! (read-only recommended, workbook structure protection) is encrypted too;
//! it is opened without asking for a password, as Excel does.
//!
//! XOR obfuscation (`wEncryptionType` 0) is not supported.

use std::io::{Cursor, Read, Seek, Write};

use md5::{Digest, Md5};
use sha1::Sha1;

use crate::ExcelError;

/// Excel's built-in password for workbooks that open without one.
pub(crate) const DEFAULT_PASSWORD: &str = "VelvetSweatshop";

const BLOCK: usize = 1024;

/// A plain RC4 cipher.
struct Rc4 {
    s: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    fn new(key: &[u8]) -> Rc4 {
        let mut s = [0u8; 256];
        for (i, v) in s.iter_mut().enumerate() {
            *v = i as u8;
        }
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
            s.swap(i, j as usize);
        }
        Rc4 { s, i: 0, j: 0 }
    }

    fn next(&mut self) -> u8 {
        self.i = self.i.wrapping_add(1);
        self.j = self.j.wrapping_add(self.s[self.i as usize]);
        self.s.swap(self.i as usize, self.j as usize);
        let k = self.s[self.i as usize].wrapping_add(self.s[self.j as usize]);
        self.s[k as usize]
    }

    fn apply(&mut self, data: &mut [u8]) {
        for b in data {
            *b ^= self.next();
        }
    }
}

fn utf16le(password: &str) -> Vec<u8> {
    password.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// The encryption described by a `FILEPASS` record.
#[derive(Debug, Clone)]
enum Scheme {
    /// RC4 1.1: the truncated intermediate hash, keyed with the block number.
    Rc4 { base: [u8; 5] },
    /// RC4 CryptoAPI: SHA-1 of salt and password, and the key length in bytes.
    CryptoApi { base: [u8; 20], key_len: usize },
}

impl Scheme {
    fn block_key(&self, block: u32) -> Vec<u8> {
        match self {
            Scheme::Rc4 { base } => {
                let mut h = Md5::new();
                h.update(base);
                h.update(block.to_le_bytes());
                h.finalize().to_vec()
            }
            Scheme::CryptoApi { base, key_len } => {
                let mut h = Sha1::new();
                h.update(base);
                h.update(block.to_le_bytes());
                let mut key = h.finalize()[..*key_len].to_vec();
                // A 40-bit key is used as 128 bits with zero padding.
                if *key_len == 5 {
                    key.resize(16, 0);
                }
                key
            }
        }
    }
}

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    d.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    d.get(i..i + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn unsupported(what: &str) -> ExcelError {
    ExcelError::Unsupported(format!("this kind of .xls encryption ({what})"))
}

/// Reads `FILEPASS` and checks `password` against its verifier. `Ok(None)`
/// when the password is wrong.
fn scheme(filepass: &[u8], password: &str) -> Result<Option<Scheme>, ExcelError> {
    let bad = || ExcelError::Read("damaged FILEPASS record".into());
    match u16_at(filepass, 0).ok_or_else(bad)? {
        0 => return Err(unsupported("XOR obfuscation")),
        1 => {}
        t => return Err(unsupported(&format!("type {t}"))),
    }
    let major = u16_at(filepass, 2).ok_or_else(bad)?;
    let minor = u16_at(filepass, 4).ok_or_else(bad)?;
    let pw = utf16le(password);
    if (major, minor) == (1, 1) {
        let salt = filepass.get(6..22).ok_or_else(bad)?;
        let verifier = filepass.get(22..38).ok_or_else(bad)?;
        let verifier_hash = filepass.get(38..54).ok_or_else(bad)?;
        let h0 = Md5::digest(&pw);
        let mut buf = Vec::with_capacity(336);
        for _ in 0..16 {
            buf.extend_from_slice(&h0[..5]);
            buf.extend_from_slice(salt);
        }
        let h1 = Md5::digest(&buf);
        let mut base = [0u8; 5];
        base.copy_from_slice(&h1[..5]);
        let s = Scheme::Rc4 { base };
        let mut check = [verifier, verifier_hash].concat();
        Rc4::new(&s.block_key(0)).apply(&mut check);
        let ok = Md5::digest(&check[..16]).as_slice() == &check[16..32];
        return Ok(ok.then_some(s));
    }
    if !(2..=4).contains(&major) || minor != 2 {
        return Err(unsupported(&format!("version {major}.{minor}")));
    }
    // EncryptionHeader follows Flags (4) and HeaderSize (4).
    let header_size = u32_at(filepass, 10).ok_or_else(bad)? as usize;
    let header = filepass.get(14..14 + header_size).ok_or_else(bad)?;
    let alg = u32_at(header, 8).ok_or_else(bad)?;
    if alg != 0 && alg != 0x6801 {
        return Err(unsupported(&format!("algorithm {alg:#x}")));
    }
    let key_bits = match u32_at(header, 16).ok_or_else(bad)? {
        0 => 40,
        n => n,
    };
    if !(40..=128).contains(&key_bits) || key_bits % 8 != 0 {
        return Err(unsupported(&format!("{key_bits}-bit key")));
    }
    let v = filepass.get(14 + header_size..).ok_or_else(bad)?;
    let salt_size = u32_at(v, 0).ok_or_else(bad)? as usize;
    let salt = v.get(4..4 + salt_size).ok_or_else(bad)?;
    let rest = v.get(4 + salt_size..).ok_or_else(bad)?;
    let verifier = rest.get(..16).ok_or_else(bad)?;
    let hash_size = u32_at(rest, 16).ok_or_else(bad)? as usize;
    let verifier_hash = rest.get(20..20 + hash_size).ok_or_else(bad)?;
    let mut h = Sha1::new();
    h.update(salt);
    h.update(&pw);
    let mut base = [0u8; 20];
    base.copy_from_slice(&h.finalize());
    let s = Scheme::CryptoApi {
        base,
        key_len: key_bits as usize / 8,
    };
    let mut check = [verifier, verifier_hash].concat();
    Rc4::new(&s.block_key(0)).apply(&mut check);
    let ok = Sha1::digest(&check[..16]).as_slice() == &check[16..16 + hash_size.min(20)];
    Ok(ok.then_some(s))
}

/// Records whose bodies are never encrypted.
fn plain_record(typ: u16) -> bool {
    matches!(
        typ,
        0x0809 // BOF
            | 0x002F // FILEPASS
            | 0x0194 // USREXCL
            | 0x0195 // FILELOCK
            | 0x00E1 // INTERFACEHDR
            | 0x0196 // RRDINFO
            | 0x0138 // RRDHEAD
    )
}

/// Decrypts the stream in place: each byte at stream position `p` that is
/// encrypted is XORed with byte `p % 1024` of block `p / 1024`'s keystream.
fn decrypt_stream(stream: &mut [u8], s: &Scheme) {
    // Byte ranges to decrypt.
    let mut ranges = Vec::new();
    let mut pos = 0;
    while pos + 4 <= stream.len() {
        let typ = u16::from_le_bytes([stream[pos], stream[pos + 1]]);
        let len = u16::from_le_bytes([stream[pos + 2], stream[pos + 3]]) as usize;
        let body = pos + 4;
        let end = (body + len).min(stream.len());
        if typ == 0x0085 {
            // BOUNDSHEET: the stream position of the sheet stays plain.
            ranges.push((body + 4).min(end)..end);
        } else if !plain_record(typ) {
            ranges.push(body..end);
        }
        pos = body + len;
    }
    let mut block = usize::MAX;
    let mut cipher = Rc4::new(&[0]);
    let mut at = 0; // keystream position within the block
    for r in ranges {
        for p in r {
            let b = p / BLOCK;
            if b != block {
                block = b;
                cipher = Rc4::new(&s.block_key(b as u32));
                at = 0;
            }
            // Skip keystream up to this position.
            while at < p % BLOCK {
                cipher.next();
                at += 1;
            }
            stream[p] ^= cipher.next();
            at += 1;
        }
    }
}

/// The FILEPASS record of a Workbook stream, and its position, if the
/// workbook is encrypted.
fn find_filepass(stream: &[u8]) -> Option<(usize, &[u8])> {
    let mut pos = 0;
    while pos + 4 <= stream.len() {
        let typ = u16::from_le_bytes([stream[pos], stream[pos + 1]]);
        let len = u16::from_le_bytes([stream[pos + 2], stream[pos + 3]]) as usize;
        if typ == 0x002F {
            return Some((pos, stream.get(pos + 4..pos + 4 + len)?));
        }
        // FILEPASS comes right after the first records of the globals.
        if typ == 0x000A {
            return None;
        }
        pos += 4 + len;
    }
    None
}

/// Whether the compound file at `r` holds an encrypted workbook.
pub(crate) fn is_encrypted<R: Read + Seek>(r: R) -> bool {
    let Ok(mut cf) = cfb::CompoundFile::open(r) else {
        return false;
    };
    let Some(name) = stream_name(&cf) else {
        return false;
    };
    let mut stream = Vec::new();
    cf.open_stream(name)
        .and_then(|mut s| s.read_to_end(&mut stream))
        .is_ok()
        && find_filepass(&stream).is_some()
}

fn stream_name<F>(cf: &cfb::CompoundFile<F>) -> Option<&'static str> {
    ["/Workbook", "/Book", "/WORKBOOK", "/BOOK"]
        .into_iter()
        .find(|n| cf.is_stream(n))
}

/// Decrypts an encrypted `.xls` file into a new compound file in memory.
/// Tries `password`, then Excel's default password. `Ok(None)` when the file
/// is not encrypted.
pub(crate) fn decrypt(
    bytes: Vec<u8>,
    password: Option<&str>,
) -> Result<Option<Vec<u8>>, ExcelError> {
    let mut cf =
        cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|e| ExcelError::Read(e.to_string()))?;
    let Some(name) = stream_name(&cf) else {
        return Ok(None);
    };
    let mut stream = Vec::new();
    cf.open_stream(name)?.read_to_end(&mut stream)?;
    let Some((at, filepass)) = find_filepass(&stream) else {
        return Ok(None);
    };
    let mut found = scheme(filepass, DEFAULT_PASSWORD)?;
    if found.is_none() {
        let Some(pw) = password else {
            return Err(ExcelError::Encrypted);
        };
        found = scheme(filepass, pw)?;
    }
    let Some(s) = found else {
        return Err(ExcelError::WrongPassword);
    };
    decrypt_stream(&mut stream, &s);
    // FILEPASS becomes a record no reader knows, so the workbook reads as
    // unencrypted; its length stays, so stream positions are unchanged.
    stream[at..at + 2].copy_from_slice(&0x7FFFu16.to_le_bytes());
    let mut out = cf.create_stream(name)?;
    out.write_all(&stream)?;
    out.flush()?;
    drop(out);
    cf.flush()?;
    Ok(Some(cf.into_inner().into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc4_known_answer() {
        // RFC 6229 is for longer keys; this is the classic "Key"/"Plaintext" vector.
        let mut data = *b"Plaintext";
        Rc4::new(b"Key").apply(&mut data);
        assert_eq!(data, [0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]);
    }
}
