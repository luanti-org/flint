//! deflate for schematics: libdeflate natively, pure Rust `miniz_oxide` on wasm, where libdeflate's C can't be built
//! without a wasm C toolchain. same API as `libdeflater`'s, so callers don't change

#[cfg(not(target_arch = "wasm32"))]
pub use libdeflater::{CompressionLvl, Compressor, DecompressionError, Decompressor, crc32};

#[cfg(target_arch = "wasm32")]
pub use miniz::*;

#[cfg(target_arch = "wasm32")]
mod miniz {
    use std::fmt;

    use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
    use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};

    pub fn crc32(data: &[u8]) -> u32 {
        crc32fast::hash(data)
    }

    #[derive(Clone, Copy)]
    pub struct CompressionLvl(u8);

    impl CompressionLvl {
        pub fn best() -> Self {
            Self(10)
        }
    }

    impl Default for CompressionLvl {
        fn default() -> Self {
            Self(6)
        }
    }

    #[derive(Debug)]
    pub struct CompressionError;

    impl fmt::Display for CompressionError {
        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("the compressed data doesn't fit")
        }
    }

    pub struct Compressor(CompressionLvl);

    /// generous: stored blocks cost 5 bytes per 64 KiB at worst, plus the zlib header and checksum
    fn bound(len: usize) -> usize {
        len + len / 1024 * 5 + 64
    }

    fn copy_into(packed: Vec<u8>, out: &mut [u8]) -> Result<usize, CompressionError> {
        let target = out.get_mut(..packed.len()).ok_or(CompressionError)?;
        target.copy_from_slice(&packed);
        Ok(packed.len())
    }

    impl Compressor {
        pub fn new(level: CompressionLvl) -> Self {
            Self(level)
        }

        pub fn zlib_compress_bound(&mut self, len: usize) -> usize {
            bound(len)
        }

        pub fn deflate_compress_bound(&mut self, len: usize) -> usize {
            bound(len)
        }

        pub fn zlib_compress(&mut self, data: &[u8], out: &mut [u8]) -> Result<usize, CompressionError> {
            copy_into(compress_to_vec_zlib(data, self.0.0), out)
        }

        pub fn deflate_compress(&mut self, data: &[u8], out: &mut [u8]) -> Result<usize, CompressionError> {
            copy_into(compress_to_vec(data, self.0.0), out)
        }
    }

    #[derive(Debug)]
    pub enum DecompressionError {
        BadData,
        InsufficientSpace,
    }

    pub struct Decompressor;

    impl Decompressor {
        pub fn new() -> Self {
            Self
        }

        pub fn zlib_decompress(&mut self, data: &[u8], out: &mut [u8]) -> Result<usize, DecompressionError> {
            Self::finish(decompress_to_vec_zlib_with_limit(data, out.len()), out)
        }

        pub fn deflate_decompress(&mut self, data: &[u8], out: &mut [u8]) -> Result<usize, DecompressionError> {
            Self::finish(decompress_to_vec_with_limit(data, out.len()), out)
        }

        fn finish(
            result: Result<Vec<u8>, miniz_oxide::inflate::DecompressError>,
            out: &mut [u8],
        ) -> Result<usize, DecompressionError> {
            match result {
                Ok(unpacked) => {
                    out[..unpacked.len()].copy_from_slice(&unpacked);
                    Ok(unpacked.len())
                }
                Err(e) if e.status == TINFLStatus::HasMoreOutput => Err(DecompressionError::InsufficientSpace),
                Err(_) => Err(DecompressionError::BadData),
            }
        }
    }
}
