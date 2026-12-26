// libjpeg reports fatal errors with setjmp/longjmp, so this part stays in C.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <setjmp.h>
#include <jpeglib.h>

typedef struct { struct jpeg_error_mgr pub; jmp_buf jb; } Err;

static void on_error(j_common_ptr c) { longjmp(((Err *)c->err)->jb, 1); }
static void on_message(j_common_ptr c) { (void)c; }

static void init_err(Err *e) {
    jpeg_std_error(&e->pub);
    e->pub.error_exit = on_error;
    e->pub.output_message = on_message;
}

#define ICC_TAG "ICC_PROFILE"
#define ICC_HEAD 14

// Re-packs the DCT coefficients: pixels are bit-identical. Keeps ICC, drops other metadata.
int icj_optimize(const uint8_t *in, size_t len, const uint8_t *exif, unsigned exif_len,
                 uint8_t **out, unsigned long *out_len) {
    struct jpeg_decompress_struct d;
    struct jpeg_compress_struct c;
    Err e;
    memset(&d, 0, sizeof d);
    memset(&c, 0, sizeof c);
    init_err(&e);
    d.err = c.err = &e.pub;
    if (setjmp(e.jb)) goto fail;
    jpeg_create_decompress(&d);
    jpeg_create_compress(&c);
    jpeg_mem_src(&d, in, len);
    jpeg_save_markers(&d, JPEG_APP0 + 2, 0xFFFF);
    jpeg_read_header(&d, TRUE);
    jvirt_barray_ptr *coef = jpeg_read_coefficients(&d);
    if (e.pub.num_warnings) goto fail; // damaged file: never replace the original
    jpeg_copy_critical_parameters(&d, &c);
    jpeg_simple_progression(&c);
    c.optimize_coding = TRUE;
    jpeg_mem_dest(&c, out, out_len);
    jpeg_write_coefficients(&c, coef);
    if (exif_len) jpeg_write_marker(&c, JPEG_APP0 + 1, exif, exif_len);
    for (jpeg_saved_marker_ptr m = d.marker_list; m; m = m->next)
        if (m->data_length > ICC_HEAD && !memcmp(m->data, ICC_TAG, 12))
            jpeg_write_marker(&c, m->marker, m->data, m->data_length);
    jpeg_finish_compress(&c);
    jpeg_finish_decompress(&d);
    jpeg_destroy_compress(&c);
    jpeg_destroy_decompress(&d);
    return 1;
fail:
    jpeg_destroy_compress(&c);
    jpeg_destroy_decompress(&d);
    return 0;
}

int icj_encode(const uint8_t *rgba, unsigned w, unsigned h, int quality,
               const uint8_t *icc, size_t icc_len, uint8_t **out, unsigned long *out_len) {
    struct jpeg_compress_struct c;
    Err e;
    memset(&c, 0, sizeof c);
    init_err(&e);
    c.err = &e.pub;
    if (setjmp(e.jb)) {
        jpeg_destroy_compress(&c);
        return 0;
    }
    jpeg_create_compress(&c);
    jpeg_mem_dest(&c, out, out_len);
    c.image_width = w;
    c.image_height = h;
    c.input_components = 4;
    c.in_color_space = JCS_EXT_RGBX;
    jpeg_set_defaults(&c); // mozjpeg defaults: progressive, trellis, optimized scans
    jpeg_set_quality(&c, quality, TRUE);
    int samp = quality >= 90 ? 1 : 2;
    c.comp_info[0].h_samp_factor = c.comp_info[0].v_samp_factor = samp;
    jpeg_start_compress(&c, TRUE);
    if (icc_len) jpeg_write_icc_profile(&c, icc, (unsigned)icc_len);
    while (c.next_scanline < h) {
        JSAMPROW row = (JSAMPROW)(rgba + (size_t)c.next_scanline * w * 4);
        jpeg_write_scanlines(&c, &row, 1);
    }
    jpeg_finish_compress(&c);
    jpeg_destroy_compress(&c);
    return 1;
}
