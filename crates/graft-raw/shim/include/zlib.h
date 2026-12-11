// Graft's stand-in for zlib.h. LibRaw needs only uncompress() (deflate-compressed DNGs, such as
// HDR merges); Graft provides it in Rust with miniz_oxide (src/zlib.rs). The private name keeps
// it from clashing with a real zlib linked into the same program.
#ifndef GRAFT_ZLIB_H
#define GRAFT_ZLIB_H

#ifdef __cplusplus
extern "C" {
#endif

typedef unsigned char Bytef;
typedef unsigned long uLong;
typedef unsigned long uLongf;

#define Z_OK 0
#define Z_DATA_ERROR (-3)
#define Z_BUF_ERROR (-5)

#define uncompress graft_zlib_uncompress
int graft_zlib_uncompress(Bytef *dest, uLongf *destLen, const Bytef *source, uLong sourceLen);

#ifdef __cplusplus
}
#endif

#endif
