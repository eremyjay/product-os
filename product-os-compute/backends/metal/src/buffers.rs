use std::any::Any;
use std::sync::Arc;

use crate::device_buffer::{
    BlasLevel3BuffersF32, DeviceBufferF32, DeviceMemF32, ExternalDeviceBufferF32,
    MatrixLayoutDeviceF32, MatrixLayoutDeviceF32Mut,
};
use crate::runtime::{BlasTranspose, ComputeError};

use super::imp::{trans_i32, MetalCtx, MetalDevice};
use super::sys;

#[derive(Debug)]
struct MetalBuffer {
    ctx: Arc<MetalCtx>,
    buf: *mut sys::PoMetalBuffer,
    float_capacity: usize,
}

unsafe impl Send for MetalBuffer {}
unsafe impl Sync for MetalBuffer {}

impl Drop for MetalBuffer {
    fn drop(&mut self) {
        let b = self.buf;
        self.buf = std::ptr::null_mut();
        if !b.is_null() {
            unsafe {
                sys::po_metal_buffer_free(b);
            }
        }
    }
}

impl ExternalDeviceBufferF32 for MetalBuffer {
    fn float_capacity(&self) -> usize {
        self.float_capacity
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn metal_parts(
    buf: &DeviceBufferF32,
) -> Result<(&MetalBuffer, *mut sys::PoMetalBuffer, usize), ComputeError> {
    let ext = buf
        .external_as::<MetalBuffer>()
        .ok_or(ComputeError::InvalidArgument("not a Metal device buffer"))?;
    Ok((ext, ext.buf, ext.float_capacity))
}

impl DeviceMemF32 for MetalDevice {
    fn device_alloc_f32(&self, len: usize) -> Result<DeviceBufferF32, ComputeError> {
        if len == 0 {
            return Err(ComputeError::InvalidArgument(
                "device_alloc_f32 len must be > 0",
            ));
        }
        let mut err = vec![0u8; 512];
        let p = unsafe {
            sys::po_metal_buffer_create(self.ctx.0, len, err.as_mut_ptr().cast(), err.len())
        };
        if p.is_null() {
            return Err(ComputeError::Metal(
                String::from_utf8_lossy(&err).into_owned(),
            ));
        }
        Ok(DeviceBufferF32::from_external(Arc::new(MetalBuffer {
            ctx: self.ctx.clone(),
            buf: p,
            float_capacity: len,
        })))
    }

    fn copy_host_to_device(
        &self,
        dst: &DeviceBufferF32,
        src: &[f32],
        dst_float_offset: usize,
    ) -> Result<(), ComputeError> {
        let (ctx, buf, cap) = metal_parts(dst)?;
        if !Arc::ptr_eq(&ctx.ctx, &self.ctx) {
            return Err(ComputeError::InvalidArgument(
                "buffer belongs to another Metal device context",
            ));
        }
        let end = dst_float_offset
            .checked_add(src.len())
            .ok_or(ComputeError::InvalidArgument("copy overflow"))?;
        if end > cap {
            return Err(ComputeError::InvalidArgument(
                "copy_host_to_device: out of range",
            ));
        }
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_buffer_copy_h2d(
                self.ctx.0,
                buf,
                src.as_ptr(),
                dst_float_offset,
                src.len(),
                err.as_mut_ptr().cast(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(ComputeError::Metal(
                String::from_utf8_lossy(&err).into_owned(),
            ));
        }
        Ok(())
    }

    fn copy_device_to_host(
        &self,
        src: &DeviceBufferF32,
        dst: &mut [f32],
        src_float_offset: usize,
    ) -> Result<(), ComputeError> {
        let (ctx, buf, cap) = metal_parts(src)?;
        if !Arc::ptr_eq(&ctx.ctx, &self.ctx) {
            return Err(ComputeError::InvalidArgument(
                "buffer belongs to another Metal device context",
            ));
        }
        let end = src_float_offset
            .checked_add(dst.len())
            .ok_or(ComputeError::InvalidArgument("copy overflow"))?;
        if end > cap {
            return Err(ComputeError::InvalidArgument(
                "copy_device_to_host: out of range",
            ));
        }
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_buffer_copy_d2h(
                self.ctx.0,
                buf,
                dst.as_mut_ptr(),
                src_float_offset,
                dst.len(),
                err.as_mut_ptr().cast(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(ComputeError::Metal(
                String::from_utf8_lossy(&err).into_owned(),
            ));
        }
        Ok(())
    }
}

impl BlasLevel3BuffersF32 for MetalDevice {
    fn gemm_f32_buffers(
        &self,
        trans_a: BlasTranspose,
        trans_b: BlasTranspose,
        alpha: f32,
        a: MatrixLayoutDeviceF32<'_>,
        b: MatrixLayoutDeviceF32<'_>,
        beta: f32,
        c: MatrixLayoutDeviceF32Mut<'_>,
    ) -> Result<(), ComputeError> {
        let (m, k) = a.logical_dims(trans_a);
        let (k2, n) = b.logical_dims(trans_b);
        if k != k2 {
            return Err(ComputeError::InvalidArgument(
                "gemm_f32_buffers: inner dimensions must match",
            ));
        }
        let (cm, cn) = c.logical_dims(BlasTranspose::NoTrans);
        if cm != m || cn != n {
            return Err(ComputeError::InvalidArgument(
                "gemm_f32_buffers: C shape mismatch",
            ));
        }
        let (ca, bufa, _) = metal_parts(a.buffer)?;
        let (cb, bufb, _) = metal_parts(b.buffer)?;
        let (cc, bufc, _) = metal_parts(c.buffer)?;
        if !Arc::ptr_eq(&ca.ctx, &self.ctx)
            || !Arc::ptr_eq(&cb.ctx, &self.ctx)
            || !Arc::ptr_eq(&cc.ctx, &self.ctx)
        {
            return Err(ComputeError::InvalidArgument(
                "buffers must belong to this Metal device",
            ));
        }
        let mut err = vec![0u8; 512];
        let rc = unsafe {
            sys::po_metal_gemm_f32_bufs(
                self.ctx.0,
                trans_i32(trans_a),
                trans_i32(trans_b),
                alpha,
                bufa,
                a.ld as u32,
                a.rows as u32,
                a.cols as u32,
                bufb,
                b.ld as u32,
                b.rows as u32,
                b.cols as u32,
                beta,
                bufc,
                c.ld as u32,
                c.rows as u32,
                c.cols as u32,
                a.float_offset,
                b.float_offset,
                c.float_offset,
                err.as_mut_ptr().cast(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(ComputeError::Metal(
                String::from_utf8_lossy(&err).into_owned(),
            ));
        }
        Ok(())
    }
}
