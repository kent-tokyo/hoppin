//! Verify bytes actually delivered to the CSV decoder, without a second read.
use sha2::{Digest, Sha256};
use std::io::{self, Read};

pub(crate) struct VerifiedReader<R> {
    inner: R,
    digest: Sha256,
    expected: [u8; 32],
    expected_bytes: Option<u64>,
    bytes: u64,
    result: Option<bool>,
}

impl<R> VerifiedReader<R> {
    pub(crate) fn new(inner: R, expected: [u8; 32], expected_bytes: Option<u64>) -> Self {
        Self {
            inner,
            digest: Sha256::new(),
            expected,
            expected_bytes,
            bytes: 0,
            result: None,
        }
    }
}

impl<R: Read> Read for VerifiedReader<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        if let Some(ok) = self.result {
            return if ok {
                Ok(0)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "CSV input failed its expected digest or byte count",
                ))
            };
        }
        let n = self.inner.read(output)?;
        if n != 0 {
            self.bytes = self
                .bytes
                .checked_add(n as u64)
                .ok_or_else(|| io::Error::other("CSV byte count overflow"))?;
            if self
                .expected_bytes
                .is_some_and(|expected| self.bytes > expected)
            {
                self.result = Some(false);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "CSV input failed its expected digest or byte count",
                ));
            }
            self.digest.update(&output[..n]);
            return Ok(n);
        }
        let digest: [u8; 32] = self.digest.clone().finalize().into();
        let ok =
            digest == self.expected && self.expected_bytes.is_none_or(|size| size == self.bytes);
        self.result = Some(ok);
        if ok {
            Ok(0)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "CSV input failed its expected digest or byte count",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn validates_bytes_across_chunks_and_never_swallows_a_mismatch() {
        let input = b"code\n00123\n";
        let digest: [u8; 32] = Sha256::digest(input).into();
        let mut reader = VerifiedReader::new(Cursor::new(input), digest, Some(input.len() as u64));
        assert_eq!(reader.read(&mut []).unwrap(), 0);
        let mut data = Vec::new();
        reader.read_to_end(&mut data).unwrap();
        assert_eq!(data, input);
        assert_eq!(reader.read(&mut [0; 1]).unwrap(), 0);
        for (expected, size) in [([0u8; 32], None), (digest, Some(1)), (digest, Some(99))] {
            let mut reader = VerifiedReader::new(Cursor::new(input), expected, size);
            assert!(reader.read_to_end(&mut Vec::new()).is_err());
            assert!(reader.read(&mut [0; 1]).is_err());
        }
    }
}
