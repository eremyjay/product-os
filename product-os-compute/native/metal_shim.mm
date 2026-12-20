#import <Metal/Metal.h>
#import <Foundation/Foundation.h>
#include <cstring>
#include <cstdio>
#include <vector>

#include "include/product_os_metal_shim.h"

static void write_err(char *err, size_t err_len, const char *msg) {
    if (!err || err_len == 0) {
        return;
    }
    std::snprintf(err, err_len, "%s", msg ? msg : "unknown error");
}

static const char *const kComputeMslUtf8 = R"msl(
#include <metal_stdlib>
using namespace metal;

kernel void vec_binary(
    device const float *a [[buffer(0)]],
    device const float *b [[buffer(1)]],
    device float *out [[buffer(2)]],
    constant uint &n [[buffer(3)]],
    constant uint &op [[buffer(4)]],
    uint idx [[thread_position_in_grid]]
) {
    if (idx >= n) return;
    float av = a[idx], bv = b[idx], r = 0.f;
    switch (op) {
        case 0: r = av + bv; break;
        case 1: r = av - bv; break;
        case 2: r = av * bv; break;
        case 3: r = av / bv; break;
        case 4: r = fmin(av, bv); break;
        case 5: r = fmax(av, bv); break;
        default: r = av + bv; break;
    }
    out[idx] = r;
}

kernel void vec_unary(
    device const float *a [[buffer(0)]],
    device float *out [[buffer(1)]],
    constant uint &n [[buffer(2)]],
    constant uint &op [[buffer(3)]],
    constant float &scalar [[buffer(4)]],
    uint idx [[thread_position_in_grid]]
) {
    if (idx >= n) return;
    float v = a[idx], r = 0.f;
    switch (op) {
        case 0: r = -v; break;
        case 1: r = fabs(v); break;
        case 2: r = sqrt(v); break;
        case 3: r = exp(v); break;
        case 4: r = scalar * v; break;
        default: r = v; break;
    }
    out[idx] = r;
}

kernel void axpy(
    device const float *x [[buffer(0)]],
    device float *y [[buffer(1)]],
    constant uint &n [[buffer(2)]],
    constant float &alpha [[buffer(3)]],
    uint idx [[thread_position_in_grid]]
) {
    if (idx >= n) return;
    y[idx] = alpha * x[idx] + y[idx];
}

kernel void reduce_sum_block(
    device const float *in [[buffer(0)]],
    device float *partial [[buffer(1)]],
    constant uint &n [[buffer(2)]],
    uint tid [[thread_index_in_threadgroup]],
    uint bid [[threadgroup_position_in_grid]],
    uint tpg [[threads_per_threadgroup]]
) {
    threadgroup float smem[256];
    uint base = bid * tpg;
    float v = (base + tid < n) ? in[base + tid] : 0.f;
    if (tid < 256) smem[tid] = v;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    uint stride = tpg;
    for (uint s = stride / 2; s > 0; s >>= 1) {
        if (tid < s) smem[tid] += smem[tid + s];
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    if (tid == 0) partial[bid] = smem[0];
}

kernel void reduce_min_block(
    device const float *in [[buffer(0)]],
    device float *partial [[buffer(1)]],
    constant uint &n [[buffer(2)]],
    uint tid [[thread_index_in_threadgroup]],
    uint bid [[threadgroup_position_in_grid]],
    uint tpg [[threads_per_threadgroup]]
) {
    threadgroup float smem[256];
    uint base = bid * tpg;
    float v = (base + tid < n) ? in[base + tid] : INFINITY;
    if (tid < 256) smem[tid] = v;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    for (uint s = tpg / 2; s > 0; s >>= 1) {
        if (tid < s) smem[tid] = fmin(smem[tid], smem[tid + s]);
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    if (tid == 0) partial[bid] = smem[0];
}

kernel void reduce_max_block(
    device const float *in [[buffer(0)]],
    device float *partial [[buffer(1)]],
    constant uint &n [[buffer(2)]],
    uint tid [[thread_index_in_threadgroup]],
    uint bid [[threadgroup_position_in_grid]],
    uint tpg [[threads_per_threadgroup]]
) {
    threadgroup float smem[256];
    uint base = bid * tpg;
    float v = (base + tid < n) ? in[base + tid] : -INFINITY;
    if (tid < 256) smem[tid] = v;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    for (uint s = tpg / 2; s > 0; s >>= 1) {
        if (tid < s) smem[tid] = fmax(smem[tid], smem[tid + s]);
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    if (tid == 0) partial[bid] = smem[0];
}

static inline float Aat(device const float *A, uint lda, uint trans, uint i, uint j) {
    if (trans == 0) return A[i * lda + j];
    return A[j * lda + i];
}

static inline float Bat(device const float *B, uint ldb, uint trans, uint i, uint j) {
    if (trans == 0) return B[i * ldb + j];
    return B[j * ldb + i];
}

kernel void gemv_naive(
    device const float *A [[buffer(0)]],
    device const float *x [[buffer(1)]],
    device float *y [[buffer(2)]],
    constant uint &trans_a [[buffer(3)]],
    constant float &alpha [[buffer(4)]],
    constant float &beta [[buffer(5)]],
    constant uint &lda [[buffer(6)]],
    constant uint &m [[buffer(7)]],
    constant uint &n [[buffer(8)]],
    uint row [[thread_position_in_grid]]
) {
    if (row >= m) return;
    float acc = 0.f;
    for (uint j = 0; j < n; j++) acc += Aat(A, lda, trans_a, row, j) * x[j];
    y[row] = alpha * acc + beta * y[row];
}

kernel void gemm_naive(
    device const float *A [[buffer(0)]],
    device const float *B [[buffer(1)]],
    device float *C [[buffer(2)]],
    constant uint &trans_a [[buffer(3)]],
    constant uint &trans_b [[buffer(4)]],
    constant float &alpha [[buffer(5)]],
    constant float &beta [[buffer(6)]],
    constant uint &lda [[buffer(7)]],
    constant uint &ldb [[buffer(8)]],
    constant uint &ldc [[buffer(9)]],
    constant uint &M [[buffer(10)]],
    constant uint &N [[buffer(11)]],
    constant uint &K [[buffer(12)]],
    uint tid [[thread_position_in_grid]]
) {
    uint total = M * N;
    if (tid >= total) return;
    uint row = tid / N;
    uint col = tid % N;
    float acc = 0.f;
    for (uint kk = 0; kk < K; kk++)
        acc += Aat(A, lda, trans_a, row, kk) * Bat(B, ldb, trans_b, kk, col);
    uint ix = row * ldc + col;
    C[ix] = alpha * acc + beta * C[ix];
}
)msl";

struct PoMetalCtx {
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    NSMutableDictionary<NSString *, id<MTLComputePipelineState>> *pipes;
};

static id<MTLComputePipelineState> get_pipe(PoMetalCtx *ctx, NSString *name) {
    return ctx->pipes[name];
}

static id<MTLComputePipelineState> build_pipe(
    id<MTLDevice> device,
    id<MTLLibrary> lib,
    NSString *name,
    char *err,
    size_t err_len
) {
    NSError *error = nil;
    id<MTLFunction> fn = [lib newFunctionWithName:name];
    if (!fn) {
        write_err(err, err_len, "kernel function missing");
        return nil;
    }
    id<MTLComputePipelineState> st =
        [device newComputePipelineStateWithFunction:fn error:&error];
    if (!st) {
        NSString *es = error ? [error localizedDescription] : @"pipeline failed";
        write_err(err, err_len, [es UTF8String]);
        return nil;
    }
    return st;
}

extern "C" PoMetalCtx *po_metal_ctx_create(char *err, size_t err_len) {
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) {
            write_err(err, err_len, "MTLCreateSystemDefaultDevice returned nil");
            return nullptr;
        }
        id<MTLCommandQueue> queue = [device newCommandQueue];
        if (!queue) {
            write_err(err, err_len, "newCommandQueue returned nil");
            return nullptr;
        }
        NSString *msl = [NSString stringWithUTF8String:kComputeMslUtf8];
        NSError *error = nil;
        id<MTLLibrary> library = [device newLibraryWithSource:msl options:nil error:&error];
        if (!library) {
            NSString *es = error ? [error localizedDescription] : @"Metal compile failed";
            write_err(err, err_len, [es UTF8String]);
            return nullptr;
        }
        NSMutableDictionary *pipes = [NSMutableDictionary dictionary];
        NSArray *names = @[
            @"vec_binary", @"vec_unary", @"axpy", @"reduce_sum_block", @"reduce_min_block",
            @"reduce_max_block", @"gemv_naive", @"gemm_naive"
        ];
        for (NSString *nm in names) {
            id<MTLComputePipelineState> st = build_pipe(device, library, nm, err, err_len);
            if (!st) {
                return nullptr;
            }
            pipes[nm] = st;
        }
        PoMetalCtx *ctx = new PoMetalCtx();
        ctx->device = device;
        ctx->queue = queue;
        ctx->pipes = pipes;
        return ctx;
    }
}

extern "C" void po_metal_ctx_free(PoMetalCtx *ctx) {
    if (!ctx) {
        return;
    }
    ctx->device = nil;
    ctx->queue = nil;
    ctx->pipes = nil;
    delete ctx;
}

static int dispatch_1d(
    PoMetalCtx *ctx,
    id<MTLComputePipelineState> pipe,
    size_t n,
    void (^encode)(id<MTLComputeCommandEncoder>),
    char *err,
    size_t err_len
) {
    if (!pipe) {
        write_err(err, err_len, "missing pipeline");
        return -6;
    }
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = [ctx->queue commandBuffer];
        if (!cmd) {
            write_err(err, err_len, "commandBuffer failed");
            return -3;
        }
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        if (!enc) {
            write_err(err, err_len, "computeCommandEncoder failed");
            return -4;
        }
        [enc setComputePipelineState:pipe];
        encode(enc);
        NSUInteger tw = [pipe threadExecutionWidth];
        if (tw == 0) tw = 256;
        NSUInteger tg = (n + tw - 1) / tw;
        MTLSize threadgroups = MTLSizeMake(tg, 1, 1);
        MTLSize threadsPerThreadgroup = MTLSizeMake(tw, 1, 1);
        [enc dispatchThreadgroups:threadgroups threadsPerThreadgroup:threadsPerThreadgroup];
        [enc endEncoding];
        [cmd commit];
        [cmd waitUntilCompleted];
        return 0;
    }
}

extern "C" int po_metal_vec_add_f32(
    PoMetalCtx *ctx,
    const float *a,
    const float *b,
    float *out_buf,
    size_t n,
    char *err,
    size_t err_len
) {
    return po_metal_vec_binary_f32(ctx, PO_METAL_BIN_ADD, a, b, out_buf, n, err, err_len);
}

extern "C" int po_metal_vec_binary_f32(
    PoMetalCtx *ctx,
    PoMetalBinaryOp op,
    const float *a,
    const float *b,
    float *out_buf,
    size_t n,
    char *err,
    size_t err_len
) {
    if (!ctx || !a || !b || !out_buf) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    if (n == 0) return 0;
    @autoreleasepool {
        const NSUInteger nbytes = (NSUInteger)(n * sizeof(float));
        id<MTLBuffer> bufA =
            [ctx->device newBufferWithBytes:a length:nbytes options:MTLResourceStorageModeShared];
        id<MTLBuffer> bufB =
            [ctx->device newBufferWithBytes:b length:nbytes options:MTLResourceStorageModeShared];
        id<MTLBuffer> bufOut =
            [ctx->device newBufferWithBytes:out_buf length:nbytes options:MTLResourceStorageModeShared];
        if (!bufA || !bufB || !bufOut) {
            write_err(err, err_len, "newBuffer failed");
            return -2;
        }
        id<MTLComputePipelineState> pipe = get_pipe(ctx, @"vec_binary");
        uint32_t n32 = (uint32_t)n;
        uint32_t op32 = (uint32_t)op;
        int rc = dispatch_1d(ctx, pipe, n, ^(id<MTLComputeCommandEncoder> enc) {
              [enc setBuffer:bufA offset:0 atIndex:0];
              [enc setBuffer:bufB offset:0 atIndex:1];
              [enc setBuffer:bufOut offset:0 atIndex:2];
              [enc setBytes:&n32 length:sizeof(n32) atIndex:3];
              [enc setBytes:&op32 length:sizeof(op32) atIndex:4];
            }, err, err_len);
        if (rc != 0) return rc;
        void *p = [bufOut contents];
        if (!p) {
            write_err(err, err_len, "buffer contents nil");
            return -5;
        }
        std::memcpy(out_buf, p, nbytes);
        return 0;
    }
}

extern "C" int po_metal_vec_unary_f32(
    PoMetalCtx *ctx,
    PoMetalUnaryOp op,
    float scalar,
    const float *a,
    float *out_buf,
    size_t n,
    char *err,
    size_t err_len
) {
    if (!ctx || !a || !out_buf) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    if (n == 0) return 0;
    @autoreleasepool {
        const NSUInteger nbytes = (NSUInteger)(n * sizeof(float));
        id<MTLBuffer> bufA =
            [ctx->device newBufferWithBytes:a length:nbytes options:MTLResourceStorageModeShared];
        id<MTLBuffer> bufOut =
            [ctx->device newBufferWithBytes:out_buf length:nbytes options:MTLResourceStorageModeShared];
        if (!bufA || !bufOut) {
            write_err(err, err_len, "newBuffer failed");
            return -2;
        }
        id<MTLComputePipelineState> pipe = get_pipe(ctx, @"vec_unary");
        uint32_t n32 = (uint32_t)n;
        uint32_t op32 = (uint32_t)op;
        int rc = dispatch_1d(ctx, pipe, n, ^(id<MTLComputeCommandEncoder> enc) {
              [enc setBuffer:bufA offset:0 atIndex:0];
              [enc setBuffer:bufOut offset:0 atIndex:1];
              [enc setBytes:&n32 length:sizeof(n32) atIndex:2];
              [enc setBytes:&op32 length:sizeof(op32) atIndex:3];
              [enc setBytes:&scalar length:sizeof(scalar) atIndex:4];
            }, err, err_len);
        if (rc != 0) return rc;
        std::memcpy(out_buf, [bufOut contents], nbytes);
        return 0;
    }
}

extern "C" int po_metal_axpy_f32(
    PoMetalCtx *ctx,
    float alpha,
    const float *x,
    float *y,
    size_t n,
    char *err,
    size_t err_len
) {
    if (!ctx || !x || !y) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    if (n == 0) return 0;
    @autoreleasepool {
        const NSUInteger nbytes = (NSUInteger)(n * sizeof(float));
        id<MTLBuffer> bufX =
            [ctx->device newBufferWithBytes:x length:nbytes options:MTLResourceStorageModeShared];
        id<MTLBuffer> bufY =
            [ctx->device newBufferWithBytes:y length:nbytes options:MTLResourceStorageModeShared];
        if (!bufX || !bufY) {
            write_err(err, err_len, "newBuffer failed");
            return -2;
        }
        id<MTLComputePipelineState> pipe = get_pipe(ctx, @"axpy");
        uint32_t n32 = (uint32_t)n;
        int rc = dispatch_1d(ctx, pipe, n, ^(id<MTLComputeCommandEncoder> enc) {
              [enc setBuffer:bufX offset:0 atIndex:0];
              [enc setBuffer:bufY offset:0 atIndex:1];
              [enc setBytes:&n32 length:sizeof(n32) atIndex:2];
              [enc setBytes:&alpha length:sizeof(alpha) atIndex:3];
            }, err, err_len);
        if (rc != 0) return rc;
        std::memcpy(y, [bufY contents], nbytes);
        return 0;
    }
}

static int reduce_loop(
    PoMetalCtx *ctx,
    NSString *kernelName,
    const float *hostIn,
    size_t n,
    float *hostOut,
    char *err,
    size_t err_len
) {
    if (n == 0) {
        write_err(err, err_len, "empty reduction");
        return -10;
    }
    @autoreleasepool {
        id<MTLComputePipelineState> pipe = get_pipe(ctx, kernelName);
        if (!pipe) {
            write_err(err, err_len, "missing reduce pipeline");
            return -6;
        }
        const NSUInteger tpg = 256;
        id<MTLBuffer> bufCur =
            [ctx->device newBufferWithBytes:hostIn
                                     length:n * sizeof(float)
                                    options:MTLResourceStorageModeShared];
        if (!bufCur) {
            write_err(err, err_len, "newBuffer failed");
            return -2;
        }
        size_t cur_n = n;
        id<MTLBuffer> bufPartial =
            [ctx->device newBufferWithLength:((n + tpg - 1) / tpg + 1) * sizeof(float)
                                       options:MTLResourceStorageModeShared];
        if (!bufPartial) {
            write_err(err, err_len, "partial buffer failed");
            return -2;
        }
        while (true) {
            uint32_t blocks = (uint32_t)((cur_n + tpg - 1) / tpg);
            uint32_t n32 = (uint32_t)cur_n;
            id<MTLCommandBuffer> cmd = [ctx->queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
            [enc setComputePipelineState:pipe];
            [enc setBuffer:bufCur offset:0 atIndex:0];
            [enc setBuffer:bufPartial offset:0 atIndex:1];
            [enc setBytes:&n32 length:sizeof(n32) atIndex:2];
            MTLSize threadgroups = MTLSizeMake(blocks, 1, 1);
            MTLSize threadsPerThreadgroup = MTLSizeMake(tpg, 1, 1);
            [enc dispatchThreadgroups:threadgroups threadsPerThreadgroup:threadsPerThreadgroup];
            [enc endEncoding];
            [cmd commit];
            [cmd waitUntilCompleted];
            if (blocks == 1) {
                std::memcpy(hostOut, [bufPartial contents], sizeof(float));
                return 0;
            }
            const float *src = (const float *)[bufPartial contents];
            bufCur = [ctx->device newBufferWithBytes:src
                                               length:blocks * sizeof(float)
                                              options:MTLResourceStorageModeShared];
            if (!bufCur) {
                write_err(err, err_len, "newBuffer cur failed");
                return -2;
            }
            cur_n = blocks;
        }
    }
}

extern "C" int po_metal_reduce_sum_f32(
    PoMetalCtx *ctx,
    const float *a,
    size_t n,
    float *out_scalar,
    char *err,
    size_t err_len
) {
    if (!ctx || !a || !out_scalar) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    return reduce_loop(ctx, @"reduce_sum_block", a, n, out_scalar, err, err_len);
}

extern "C" int po_metal_reduce_dot_f32(
    PoMetalCtx *ctx,
    const float *a,
    const float *b,
    size_t n,
    float *out_scalar,
    char *err,
    size_t err_len
) {
    if (!ctx || !a || !b || !out_scalar) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    if (n == 0) {
        write_err(err, err_len, "empty dot");
        return -10;
    }
    std::vector<float> tmp(n);
    int r = po_metal_vec_binary_f32(ctx, PO_METAL_BIN_MUL, a, b, tmp.data(), n, err, err_len);
    if (r != 0) {
        return r;
    }
    return po_metal_reduce_sum_f32(ctx, tmp.data(), n, out_scalar, err, err_len);
}

extern "C" int po_metal_reduce_min_f32(
    PoMetalCtx *ctx,
    const float *a,
    size_t n,
    float *out_scalar,
    char *err,
    size_t err_len
) {
    if (!ctx || !a || !out_scalar) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    return reduce_loop(ctx, @"reduce_min_block", a, n, out_scalar, err, err_len);
}

extern "C" int po_metal_reduce_max_f32(
    PoMetalCtx *ctx,
    const float *a,
    size_t n,
    float *out_scalar,
    char *err,
    size_t err_len
) {
    if (!ctx || !a || !out_scalar) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    return reduce_loop(ctx, @"reduce_max_block", a, n, out_scalar, err, err_len);
}

extern "C" int po_metal_gemv_f32(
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
) {
    if (!ctx || !a || !x || !y) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    @autoreleasepool {
        uint32_t m = (trans_a == 0) ? a_rows : a_cols;
        uint32_t n = (trans_a == 0) ? a_cols : a_rows;
        if (y_len < m) {
            write_err(err, err_len, "y too short");
            return -8;
        }
        size_t a_elems = (size_t)a_rows * (size_t)lda;
        if ((size_t)(a_rows - 1) * (size_t)lda + (size_t)a_cols > a_elems) {
            write_err(err, err_len, "A buffer smaller than layout");
            return -8;
        }
        id<MTLBuffer> bufA = [ctx->device newBufferWithBytes:a
                                                      length:a_rows * lda * sizeof(float)
                                                     options:MTLResourceStorageModeShared];
        id<MTLBuffer> bufX = [ctx->device newBufferWithBytes:x
                                                      length:n * sizeof(float)
                                                     options:MTLResourceStorageModeShared];
        id<MTLBuffer> bufY = [ctx->device newBufferWithBytes:y
                                                      length:y_len * sizeof(float)
                                                     options:MTLResourceStorageModeShared];
        if (!bufA || !bufX || !bufY) {
            write_err(err, err_len, "newBuffer failed");
            return -2;
        }
        id<MTLComputePipelineState> pipe = get_pipe(ctx, @"gemv_naive");
        uint32_t ta = (uint32_t)trans_a;
        uint32_t ld = lda;
        int rc = dispatch_1d(ctx, pipe, m, ^(id<MTLComputeCommandEncoder> enc) {
              [enc setBuffer:bufA offset:0 atIndex:0];
              [enc setBuffer:bufX offset:0 atIndex:1];
              [enc setBuffer:bufY offset:0 atIndex:2];
              [enc setBytes:&ta length:sizeof(ta) atIndex:3];
              [enc setBytes:&alpha length:sizeof(alpha) atIndex:4];
              [enc setBytes:&beta length:sizeof(beta) atIndex:5];
              [enc setBytes:&ld length:sizeof(ld) atIndex:6];
              [enc setBytes:&m length:sizeof(m) atIndex:7];
              [enc setBytes:&n length:sizeof(n) atIndex:8];
            }, err, err_len);
        if (rc != 0) return rc;
        std::memcpy(y, [bufY contents], (size_t)y_len * sizeof(float));
        return 0;
    }
}

extern "C" int po_metal_gemm_f32(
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
) {
    if (!ctx || !a || !b || !c) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    @autoreleasepool {
        uint32_t m = (trans_a == 0) ? a_rows : a_cols;
        uint32_t k = (trans_a == 0) ? a_cols : a_rows;
        uint32_t k2 = (trans_b == 0) ? b_rows : b_cols;
        uint32_t n = (trans_b == 0) ? b_cols : b_rows;
        if (k != k2 || c_rows < m || c_cols < n) {
            write_err(err, err_len, "gemm dimension mismatch");
            return -8;
        }
        id<MTLBuffer> bufA = [ctx->device newBufferWithBytes:a
                                                      length:a_rows * lda * sizeof(float)
                                                     options:MTLResourceStorageModeShared];
        id<MTLBuffer> bufB = [ctx->device newBufferWithBytes:b
                                                      length:b_rows * ldb * sizeof(float)
                                                     options:MTLResourceStorageModeShared];
        id<MTLBuffer> bufC = [ctx->device newBufferWithBytes:c
                                                      length:c_rows * ldc * sizeof(float)
                                                     options:MTLResourceStorageModeShared];
        if (!bufA || !bufB || !bufC) {
            write_err(err, err_len, "newBuffer failed");
            return -2;
        }
        id<MTLComputePipelineState> pipe = get_pipe(ctx, @"gemm_naive");
        uint32_t ta = (uint32_t)trans_a;
        uint32_t tb = (uint32_t)trans_b;
        uint32_t ldA = lda;
        uint32_t ldB = ldb;
        uint32_t ldC = ldc;
        uint32_t MM = m, NN = n, KK = k;
        size_t total = (size_t)m * (size_t)n;
        id<MTLCommandBuffer> cmd = [ctx->queue commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:pipe];
        [enc setBuffer:bufA offset:0 atIndex:0];
        [enc setBuffer:bufB offset:0 atIndex:1];
        [enc setBuffer:bufC offset:0 atIndex:2];
        [enc setBytes:&ta length:sizeof(ta) atIndex:3];
        [enc setBytes:&tb length:sizeof(tb) atIndex:4];
        [enc setBytes:&alpha length:sizeof(alpha) atIndex:5];
        [enc setBytes:&beta length:sizeof(beta) atIndex:6];
        [enc setBytes:&ldA length:sizeof(ldA) atIndex:7];
        [enc setBytes:&ldB length:sizeof(ldB) atIndex:8];
        [enc setBytes:&ldC length:sizeof(ldC) atIndex:9];
        [enc setBytes:&MM length:sizeof(MM) atIndex:10];
        [enc setBytes:&NN length:sizeof(NN) atIndex:11];
        [enc setBytes:&KK length:sizeof(KK) atIndex:12];
        NSUInteger tw = [pipe threadExecutionWidth];
        if (tw == 0) {
            tw = 256;
        }
        MTLSize threadgroups = MTLSizeMake((total + tw - 1) / tw, 1, 1);
        MTLSize threadsPerThreadgroup = MTLSizeMake(tw, 1, 1);
        [enc dispatchThreadgroups:threadgroups threadsPerThreadgroup:threadsPerThreadgroup];
        [enc endEncoding];
        [cmd commit];
        [cmd waitUntilCompleted];
        std::memcpy(c, [bufC contents], (size_t)c_rows * (size_t)ldc * sizeof(float));
        return 0;
    }
}

static id<MTLBuffer> metal_buf_from(PoMetalBuffer *p) {
    if (!p) {
        return nil;
    }
    return (__bridge id<MTLBuffer>)((void *)p);
}

extern "C" PoMetalBuffer *po_metal_buffer_create(
    PoMetalCtx *ctx,
    size_t float_count,
    char *err,
    size_t err_len
) {
    if (!ctx) {
        write_err(err, err_len, "null ctx");
        return nullptr;
    }
    if (float_count == 0) {
        write_err(err, err_len, "float_count must be > 0");
        return nullptr;
    }
    @autoreleasepool {
        id<MTLBuffer> b = [ctx->device
            newBufferWithLength:float_count * sizeof(float)
                        options:MTLResourceStorageModeShared];
        if (!b) {
            write_err(err, err_len, "newBuffer failed");
            return nullptr;
        }
        return (PoMetalBuffer *)(__bridge_retained void *)b;
    }
}

extern "C" void po_metal_buffer_free(PoMetalBuffer *buf) {
    if (!buf) {
        return;
    }
    id<MTLBuffer> b = (__bridge_transfer id<MTLBuffer>)((void *)buf);
    (void)b;
}

extern "C" int po_metal_buffer_copy_h2d(
    PoMetalCtx *ctx,
    PoMetalBuffer *buf,
    const float *src,
    size_t dst_float_offset,
    size_t float_count,
    char *err,
    size_t err_len
) {
    if (!ctx || !buf || !src) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    if (float_count == 0) {
        return 0;
    }
    id<MTLBuffer> b = metal_buf_from(buf);
    if (!b) {
        write_err(err, err_len, "invalid buffer");
        return -2;
    }
    size_t cap = [b length] / sizeof(float);
    if (dst_float_offset > cap || float_count > cap - dst_float_offset) {
        write_err(err, err_len, "copy_h2d out of range");
        return -8;
    }
    float *base = (float *)[b contents];
    std::memcpy(base + dst_float_offset, src, float_count * sizeof(float));
    (void)ctx;
    return 0;
}

extern "C" int po_metal_buffer_copy_d2h(
    PoMetalCtx *ctx,
    PoMetalBuffer *buf,
    float *dst,
    size_t src_float_offset,
    size_t float_count,
    char *err,
    size_t err_len
) {
    if (!ctx || !buf || !dst) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    if (float_count == 0) {
        return 0;
    }
    id<MTLBuffer> b = metal_buf_from(buf);
    if (!b) {
        write_err(err, err_len, "invalid buffer");
        return -2;
    }
    size_t cap = [b length] / sizeof(float);
    if (src_float_offset > cap || float_count > cap - src_float_offset) {
        write_err(err, err_len, "copy_d2h out of range");
        return -8;
    }
    float *base = (float *)[b contents];
    std::memcpy(dst, base + src_float_offset, float_count * sizeof(float));
    (void)ctx;
    return 0;
}

extern "C" int po_metal_gemm_f32_bufs(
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
) {
    if (!ctx || !a || !b || !c) {
        write_err(err, err_len, "null argument");
        return -1;
    }
    @autoreleasepool {
        uint32_t m = (trans_a == 0) ? a_rows : a_cols;
        uint32_t k = (trans_a == 0) ? a_cols : a_rows;
        uint32_t k2 = (trans_b == 0) ? b_rows : b_cols;
        uint32_t n = (trans_b == 0) ? b_cols : b_rows;
        if (k != k2 || c_rows < m || c_cols < n) {
            write_err(err, err_len, "gemm dimension mismatch");
            return -8;
        }
        id<MTLBuffer> bufA = metal_buf_from(a);
        id<MTLBuffer> bufB = metal_buf_from(b);
        id<MTLBuffer> bufC = metal_buf_from(c);
        if (!bufA || !bufB || !bufC) {
            write_err(err, err_len, "invalid buffer");
            return -2;
        }
        size_t cap_a = [bufA length] / sizeof(float);
        size_t cap_b = [bufB length] / sizeof(float);
        size_t cap_c = [bufC length] / sizeof(float);
        auto matrix_tail = [](size_t off, uint32_t rows, uint32_t cols, uint32_t ld) -> size_t {
            if (rows == 0 || cols == 0) {
                return off;
            }
            return off + (size_t)(rows - 1) * (size_t)ld + (size_t)cols;
        };
        if (matrix_tail(a_float_offset, a_rows, a_cols, lda) > cap_a
            || matrix_tail(b_float_offset, b_rows, b_cols, ldb) > cap_b
            || matrix_tail(c_float_offset, c_rows, c_cols, ldc) > cap_c) {
            write_err(err, err_len, "buffer smaller than matrix layout + offset");
            return -8;
        }
        NSUInteger off_a = (NSUInteger)(a_float_offset * sizeof(float));
        NSUInteger off_b = (NSUInteger)(b_float_offset * sizeof(float));
        NSUInteger off_c = (NSUInteger)(c_float_offset * sizeof(float));
        if (off_a > [bufA length] || off_b > [bufB length] || off_c > [bufC length]) {
            write_err(err, err_len, "matrix float offset out of range");
            return -8;
        }
        id<MTLComputePipelineState> pipe = get_pipe(ctx, @"gemm_naive");
        uint32_t ta = (uint32_t)trans_a;
        uint32_t tb = (uint32_t)trans_b;
        uint32_t ldA = lda;
        uint32_t ldB = ldb;
        uint32_t ldC = ldc;
        uint32_t MM = m, NN = n, KK = k;
        size_t total = (size_t)m * (size_t)n;
        id<MTLCommandBuffer> cmd = [ctx->queue commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:pipe];
        [enc setBuffer:bufA offset:off_a atIndex:0];
        [enc setBuffer:bufB offset:off_b atIndex:1];
        [enc setBuffer:bufC offset:off_c atIndex:2];
        [enc setBytes:&ta length:sizeof(ta) atIndex:3];
        [enc setBytes:&tb length:sizeof(tb) atIndex:4];
        [enc setBytes:&alpha length:sizeof(alpha) atIndex:5];
        [enc setBytes:&beta length:sizeof(beta) atIndex:6];
        [enc setBytes:&ldA length:sizeof(ldA) atIndex:7];
        [enc setBytes:&ldB length:sizeof(ldB) atIndex:8];
        [enc setBytes:&ldC length:sizeof(ldC) atIndex:9];
        [enc setBytes:&MM length:sizeof(MM) atIndex:10];
        [enc setBytes:&NN length:sizeof(NN) atIndex:11];
        [enc setBytes:&KK length:sizeof(KK) atIndex:12];
        NSUInteger tw = [pipe threadExecutionWidth];
        if (tw == 0) {
            tw = 256;
        }
        MTLSize threadgroups = MTLSizeMake((total + tw - 1) / tw, 1, 1);
        MTLSize threadsPerThreadgroup = MTLSizeMake(tw, 1, 1);
        [enc dispatchThreadgroups:threadgroups threadsPerThreadgroup:threadsPerThreadgroup];
        [enc endEncoding];
        [cmd commit];
        [cmd waitUntilCompleted];
        return 0;
    }
}
