#include <stddef.h>
#include <stdint.h>

// ptr is NULL on failure. Release with ic_free.
typedef struct { uint8_t *ptr; size_t len; } ICBuf;

void ic_free(ICBuf b);

// Lossless, same format, from file bytes. Drops metadata except ICC and orientation (1...8).
ICBuf ic_optimize_png(const uint8_t *data, size_t len, uint8_t orientation);
ICBuf ic_optimize_jpg(const uint8_t *data, size_t len, uint8_t orientation);
ICBuf ic_optimize_webp(const uint8_t *data, size_t len, uint8_t orientation);

// From straight-alpha RGBA8 pixels, w * 4 bytes per row. icc may be empty (= sRGB).
// quality < 0 means lossless (not available for JPG).
ICBuf ic_encode_png(const uint8_t *rgba, uint32_t w, uint32_t h, int quality, const uint8_t *icc, size_t icc_len);
ICBuf ic_encode_jpg(const uint8_t *rgba, uint32_t w, uint32_t h, int quality, const uint8_t *icc, size_t icc_len);
ICBuf ic_encode_webp(const uint8_t *rgba, uint32_t w, uint32_t h, int quality, const uint8_t *icc, size_t icc_len);

// Straight-alpha RGBA8, exact values. For still WebP files.
ICBuf ic_decode_webp(const uint8_t *data, size_t len, uint32_t *w, uint32_t *h);
