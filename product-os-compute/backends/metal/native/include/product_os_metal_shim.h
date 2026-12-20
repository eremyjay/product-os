/* C ABI for Metal compute helpers (implemented in metal_shim.mm). */
#ifndef PRODUCT_OS_METAL_SHIM_H
#define PRODUCT_OS_METAL_SHIM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct PoMetalCtx PoMetalCtx;
typedef struct PoMetalBuffer PoMetalBuffer;

/** Binary element-wise ops (see `po_metal_vec_binary_f32`). */
typedef enum PoMetalBinaryOp {
    PO_METAL_BIN_ADD = 0,
    PO_METAL_BIN_SUB = 1,
    PO_METAL_BIN_MUL = 2,
    PO_METAL_BIN_DIV = 3,
    PO_METAL_BIN_MIN = 4,
    PO_METAL_BIN_MAX = 5,
} PoMetalBinaryOp;

/** Unary element-wise ops (see `po_metal_vec_unary_f32`). */
typedef enum PoMetalUnaryOp {
    PO_METAL_UN_NEG = 0,
    PO_METAL_UN_ABS = 1,
    PO_METAL_UN_SQRT = 2,
    PO_METAL_UN_EXP = 3,
    PO_METAL_UN_SCALE = 4,
} PoMetalUnaryOp;

/**
 * Creates default Metal device, command queue, and compiled compute pipelines.
 * On failure writes a NUL-terminated message into `err` (truncated to `err_len - 1`).
 * Returns NULL on failure.
 */
PoMetalCtx *po_metal_ctx_create(char *err, size_t err_len);

void po_metal_ctx_free(PoMetalCtx *ctx);

/** `out_buf` must hold `n` floats; reads `a` and `b` (length `n`). Returns 0 on success. */
int po_metal_vec_add_f32(
    PoMetalCtx *ctx,
    const float *a,
    const float *b,
    float *out_buf,
    size_t n,
    char *err,
    size_t err_len
);

int po_metal_vec_binary_f32(
    PoMetalCtx *ctx,
    PoMetalBinaryOp op,
    const float *a,
    const float *b,
    float *out_buf,
    size_t n,
    char *err,
    size_t err_len
);

/** For `PO_METAL_UN_SCALE`, `scalar` multiplies `a`; ignored for other unary ops. */
int po_metal_vec_unary_f32(
    PoMetalCtx *ctx,
    PoMetalUnaryOp op,
    float scalar,
    const float *a,
    float *out_buf,
    size_t n,
    char *err,
    size_t err_len
);

int po_metal_reduce_sum_f32(
    PoMetalCtx *ctx,
    const float *a,
    size_t n,
    float *out_scalar,
    char *err,
    size_t err_len
);

int po_metal_reduce_dot_f32(
    PoMetalCtx *ctx,
    const float *a,
    const float *b,
    size_t n,
    float *out_scalar,
    char *err,
    size_t err_len
);

int po_metal_reduce_min_f32(
    PoMetalCtx *ctx,
    const float *a,
    size_t n,
    float *out_scalar,
    char *err,
    size_t err_len
);

int po_metal_reduce_max_f32(
    PoMetalCtx *ctx,
    const float *a,
    size_t n,
    float *out_scalar,
    char *err,
    size_t err_len
);

int po_metal_axpy_f32(
    PoMetalCtx *ctx,
    float alpha,
    const float *x,
    float *y,
    size_t n,
    char *err,
    size_t err_len
);

/** `trans_a`: 0 = NoTrans, 1 = Trans. `a` is `a_rows x a_cols` row-major with leading `lda`. */
int po_metal_gemv_f32(
    PoMetalCtx *ctx,
    int32_t trans_a,
    float alpha,
    const float *a,
    uint32_t lda,
    uint32_t a_rows,
    uint32_t a_cols,
    const float *x,
    float beta,
    float *y,
    uint32_t y_len,
    char *err,
    size_t err_len
);

int po_metal_gemm_f32(
    PoMetalCtx *ctx,
    int32_t trans_a,
    int32_t trans_b,
    float alpha,
    const float *a,
    uint32_t lda,
    uint32_t a_rows,
    uint32_t a_cols,
    const float *b,
    uint32_t ldb,
    uint32_t b_rows,
    uint32_t b_cols,
    float beta,
    float *c,
    uint32_t ldc,
    uint32_t c_rows,
    uint32_t c_cols,
    char *err,
    size_t err_len
);

/** Shared `MTLBuffer` holding `float_count` floats (storage mode shared). */
PoMetalBuffer *po_metal_buffer_create(
    PoMetalCtx *ctx,
    size_t float_count,
    char *err,
    size_t err_len
);

void po_metal_buffer_free(PoMetalBuffer *buf);

/** Copies `float_count` floats from host `src` into `buf` starting at `dst_float_offset`. */
int po_metal_buffer_copy_h2d(
    PoMetalCtx *ctx,
    PoMetalBuffer *buf,
    const float *src,
    size_t dst_float_offset,
    size_t float_count,
    char *err,
    size_t err_len
);

/** Copies `float_count` floats from `buf` starting at `src_float_offset` into host `dst`. */
int po_metal_buffer_copy_d2h(
    PoMetalCtx *ctx,
    PoMetalBuffer *buf,
    float *dst,
    size_t src_float_offset,
    size_t float_count,
    char *err,
    size_t err_len
);

/** Same semantics as `po_metal_gemm_f32` but matrices live in device buffers (reuse). */
int po_metal_gemm_f32_bufs(
    PoMetalCtx *ctx,
    int32_t trans_a,
    int32_t trans_b,
    float alpha,
    PoMetalBuffer *a,
    uint32_t lda,
    uint32_t a_rows,
    uint32_t a_cols,
    PoMetalBuffer *b,
    uint32_t ldb,
    uint32_t b_rows,
    uint32_t b_cols,
    float beta,
    PoMetalBuffer *c,
    uint32_t ldc,
    uint32_t c_rows,
    uint32_t c_cols,
    size_t a_float_offset,
    size_t b_float_offset,
    size_t c_float_offset,
    char *err,
    size_t err_len
);

#ifdef __cplusplus
}
#endif

#endif /* PRODUCT_OS_METAL_SHIM_H */
