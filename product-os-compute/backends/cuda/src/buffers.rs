use std::any::Any;
use std::sync::Arc;

use crate::device_buffer::{
    BlasLevel3BuffersF32, DeviceBufferF32, DeviceMemF32, ExternalDeviceBufferF32,
    MatrixLayoutDeviceF32, MatrixLayoutDeviceF32Mut,
};
use crate::runtime::{BlasLevel3F32, BlasTranspose, ComputeError};

use super::imp::{trans_i32, CudaDevice, CudaInner};
use super::sys;

#[derive(Debug)]
struct CudaBuffer {
    ctx: Arc<CudaInner>,
    ptr: sys::CUdeviceptr,
    float_capacity: usize,
}

impl Drop for CudaBuffer {
    fn drop(&mut self) {
        let p = self.ptr;
        self.ptr = 0;
        if p != 0 {
            let _ = unsafe { self.ctx.mem_free(p) };
        }
    }
}

impl ExternalDeviceBufferF32 for CudaBuffer {
    fn float_capacity(&self) -> usize {
        self.float_capacity
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn cuda_parts(
    buf: &DeviceBufferF32,
) -> Result<(&CudaBuffer, sys::CUdeviceptr, usize), ComputeError> {
    let ext = buf
        .external_as::<CudaBuffer>()
        .ok_or(ComputeError::InvalidArgument("not a CUDA device buffer"))?;
    Ok((ext, ext.ptr, ext.float_capacity))
}

fn cuda_gemm_ptrs(
    a: &DeviceBufferF32,
    b: &DeviceBufferF32,
    c: &DeviceBufferF32,
    dev: &CudaDevice,
) -> Result<(sys::CUdeviceptr, sys::CUdeviceptr, sys::CUdeviceptr), ComputeError> {
    let (ca, pa, _) = cuda_parts(a)?;
    let (cb, pb, _) = cuda_parts(b)?;
    let (cc, pc, _) = cuda_parts(c)?;
    if !Arc::ptr_eq(&ca.ctx, &dev.inner)
        || !Arc::ptr_eq(&cb.ctx, &dev.inner)
        || !Arc::ptr_eq(&cc.ctx, &dev.inner)
    {
        return Err(ComputeError::InvalidArgument(
            "buffers must be allocated on this CUDA device",
        ));
    }
    Ok((pa, pb, pc))
}

unsafe fn cuda_dev_plus_f32_elems(
    base: sys::CUdeviceptr,
    elem_offset: usize,
) -> Result<sys::CUdeviceptr, ComputeError> {
    let off = elem_offset
        .checked_mul(core::mem::size_of::<f32>())
        .ok_or(ComputeError::InvalidArgument("CUDA matrix offset overflow"))?;
    let addr = (base as u64)
        .checked_add(off as u64)
        .ok_or(ComputeError::InvalidArgument("CUDA matrix offset overflow"))?;
    Ok(addr as sys::CUdeviceptr)
}

impl DeviceMemF32 for CudaDevice {
    fn device_alloc_f32(&self, len: usize) -> Result<DeviceBufferF32, ComputeError> {
        if len == 0 {
            return Err(ComputeError::InvalidArgument(
                "device_alloc_f32 len must be > 0",
            ));
        }
        let ptr = unsafe { self.inner.mem_alloc_f32(len)? };
        Ok(DeviceBufferF32::from_external(Arc::new(CudaBuffer {
            ctx: self.inner.clone(),
            ptr,
            float_capacity: len,
        })))
    }

    fn copy_host_to_device(
        &self,
        dst: &DeviceBufferF32,
        src: &[f32],
        dst_float_offset: usize,
    ) -> Result<(), ComputeError> {
        let (ctx, ptr, cap) = cuda_parts(dst)?;
        if !Arc::ptr_eq(&ctx.ctx, &self.inner) {
            return Err(ComputeError::InvalidArgument(
                "buffer allocated on a different CUDA device",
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
        unsafe {
            self.inner.memcpy_h2d_f32(ptr, dst_float_offset, src)?;
        }
        Ok(())
    }

    fn copy_device_to_host(
        &self,
        src: &DeviceBufferF32,
        dst: &mut [f32],
        src_float_offset: usize,
    ) -> Result<(), ComputeError> {
        let (ctx, ptr, cap) = cuda_parts(src)?;
        if !Arc::ptr_eq(&ctx.ctx, &self.inner) {
            return Err(ComputeError::InvalidArgument(
                "buffer allocated on a different CUDA device",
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
        unsafe {
            self.inner.memcpy_d2h_f32(ptr, src_float_offset, dst)?;
        }
        Ok(())
    }
}

impl BlasLevel3BuffersF32 for CudaDevice {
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
        let (da, db, dc) = cuda_gemm_ptrs(a.buffer, b.buffer, c.buffer, self)?;
        unsafe {
            let da = cuda_dev_plus_f32_elems(da, a.float_offset)?;
            let db = cuda_dev_plus_f32_elems(db, b.float_offset)?;
            let dc = cuda_dev_plus_f32_elems(dc, c.float_offset)?;
            self.inner.launch_gemm_naive(
                da,
                db,
                dc,
                trans_i32(trans_a),
                trans_i32(trans_b),
                alpha,
                beta,
                a.ld as i32,
                b.ld as i32,
                c.ld as i32,
                m as i32,
                n as i32,
                k as i32,
            )
        }
    }
}
