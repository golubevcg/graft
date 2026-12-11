//! zlib's `uncompress` for LibRaw (see `shim/include/zlib.h`), with miniz_oxide.

use std::ffi::{c_int, c_ulong};

const Z_OK: c_int = 0;
const Z_DATA_ERROR: c_int = -3;
const Z_BUF_ERROR: c_int = -5;

/// Inflates the zlib stream `source` into `dest`; on success `*dest_len` becomes the number of
/// bytes written.
///
/// # Safety
/// `dest` must be valid for `*dest_len` bytes and `source` for `source_len` bytes, as zlib's
/// own `uncompress` requires.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn graft_zlib_uncompress(
    dest: *mut u8,
    dest_len: *mut c_ulong,
    source: *const u8,
    source_len: c_ulong,
) -> c_int {
    if dest.is_null() || dest_len.is_null() || source.is_null() {
        return Z_DATA_ERROR;
    }
    // SAFETY: the caller guarantees the buffers (see above).
    let (out, input) = unsafe {
        (
            std::slice::from_raw_parts_mut(dest, *dest_len as usize),
            std::slice::from_raw_parts(source, source_len as usize),
        )
    };
    match miniz_oxide::inflate::decompress_slice_iter_to_slice(
        out,
        std::iter::once(input),
        true,
        false,
    ) {
        Ok(n) => {
            // SAFETY: as above.
            unsafe { *dest_len = n as c_ulong };
            Z_OK
        }
        Err(miniz_oxide::inflate::TINFLStatus::HasMoreOutput) => Z_BUF_ERROR,
        Err(_) => Z_DATA_ERROR,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inflates_zlib_streams() {
        let data: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(&data, 6);
        let mut out = vec![0u8; data.len()];
        let mut len = out.len() as c_ulong;
        let rc = unsafe {
            graft_zlib_uncompress(
                out.as_mut_ptr(),
                &mut len,
                packed.as_ptr(),
                packed.len() as c_ulong,
            )
        };
        assert_eq!((rc, len as usize), (Z_OK, data.len()));
        assert_eq!(out, data);
        // Too small a buffer.
        let mut small = vec![0u8; 100];
        let mut len = small.len() as c_ulong;
        let rc = unsafe {
            graft_zlib_uncompress(
                small.as_mut_ptr(),
                &mut len,
                packed.as_ptr(),
                packed.len() as c_ulong,
            )
        };
        assert_eq!(rc, Z_BUF_ERROR);
    }
}
