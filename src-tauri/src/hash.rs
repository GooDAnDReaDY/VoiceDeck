//! Streamed SHA-256 of a file.
//!
//! The read buffer lives on the heap on purpose: a large stack array here
//! overflows the default 1 MiB stack of the Windows UI thread as soon as
//! hashing runs on it.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

/// Read chunk for [`sha256_file`]. It only shapes memory traffic: the file is
/// hashed in whatever pieces it arrives in, so the digest never depends on it.
const READ_CHUNK: usize = 256 * 1024;

/// Lowercase hex SHA-256 of a whole file, read in heap-allocated chunks so the
/// size of the caller's stack does not matter.
pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("open: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; READ_CHUNK];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("voicedeck-hash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test dir");
        dir
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The hasher used to keep a 1 MiB read buffer on the stack, which is the
    /// whole default stack of the Windows UI thread.
    #[test]
    fn hashes_a_file_larger_than_the_buffer_on_a_small_stack() {
        let dir = test_dir("small-stack");
        let path = dir.join("large.bin");
        // Several read chunks plus a ragged tail, so chunk boundaries and the
        // final partial read are both exercised.
        let mut data = vec![0u8; READ_CHUNK * 4 + 123];
        for (i, b) in data.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        std::fs::write(&path, &data).expect("write test file");

        let hashed = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || sha256_file(&path))
            .expect("spawn small-stack thread")
            .join();

        let _ = std::fs::remove_dir_all(&dir);
        let hash = hashed
            .expect("hashing must fit a small stack")
            .expect("hash the file");
        let mut expected = Sha256::new();
        expected.update(&data);
        assert_eq!(hash, hex(&expected.finalize()));
    }

    #[test]
    fn matches_the_sha_256_test_vector_and_reports_a_missing_file() {
        let dir = test_dir("vector");
        let path = dir.join("abc.bin");
        std::fs::write(&path, b"abc").expect("write test file");
        // FIPS 180-2 test vector for SHA-256("abc").
        assert_eq!(
            sha256_file(&path).expect("hash the file"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let err = sha256_file(&dir.join("missing.bin")).expect_err("missing file");
        assert!(err.starts_with("open: "), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
