//! Pre-allocated `f32` storage for repeated host↔device transfers and in-place GEMM.
//!
//! Use [`DeviceMemF32`] to allocate buffers and copy slices, then
//! [`BlasLevel3BuffersF32::gemm_f32_buffers`] to multiply matrices already resident on
//! the device without reallocating GPU memory each call.

use std::any::Any;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

#[cfg(feature = "backend_cpu_simd")]
use crate::backend::cpu_simd::CpuSimdDevice;
use crate::runtime::{
    BlasLevel3F32, BlasTranspose, ComputeDevice, ComputeError, MatrixLayoutF32,
    MatrixLayoutF32Mut,
};

/// Exclusive end index (`one_past_last`) of the `f32` range occupied by a row-major matrix
/// whose first element is at `float_offset` in the backing buffer.
fn device_matrix_exclusive_end(
    float_offset: usize,
    rows: usize,
    cols: usize,
    ld: usize,
) -> Result<usize, ComputeError> {
    if ld < cols {
        return Err(ComputeError::InvalidArgument(
            "leading dimension ld must be >= cols",
        ));
    }
    if rows == 0 || cols == 0 {
        return Ok(float_offset);
    }
    let span = (rows - 1)
        .checked_mul(ld)
        .and_then(|x| x.checked_add(cols))
        .ok_or(ComputeError::InvalidArgument("matrix dimensions overflow"))?;
    float_offset
        .checked_add(span)
        .ok_or(ComputeError::InvalidArgument("matrix layout overflow"))
}

/// Backend-owned device allocation payload.
pub trait ExternalDeviceBufferF32: Any + Send + Sync + std::fmt::Debug {
    /// Stable `f32` capacity for this allocation.
    fn float_capacity(&self) -> usize;

    /// Dynamic downcast hook for backend crates.
    fn as_any(&self) -> &dyn Any;
}

#[derive(Debug)]
enum DeviceBufferRepr {
    Cpu(RwLock<Vec<f32>>),
    External(Arc<dyn ExternalDeviceBufferF32>),
}

/// Owning `f32` buffer tied to a specific device allocation.
///
/// Cloning is shallow (`Arc`); dropping the last handle frees the backing allocation.
#[derive(Clone, Debug)]
pub struct DeviceBufferF32(Arc<DeviceBufferRepr>);

/// Row-major matrix view into a [`DeviceBufferF32`] (immutable).
#[derive(Clone, Copy, Debug)]
pub struct MatrixLayoutDeviceF32<'a> {
    /// Storage backing the matrix.
    pub buffer: &'a DeviceBufferF32,
    /// Index of the first `f32` of the matrix inside `buffer`.
    pub float_offset: usize,
    /// Stored row count.
    pub rows: usize,
    /// Stored column count.
    pub cols: usize,
    /// Leading dimension (≥ `cols`).
    pub ld: usize,
}

/// Row-major matrix view into a [`DeviceBufferF32`] (mutable `C` in GEMM).
#[derive(Debug)]
pub struct MatrixLayoutDeviceF32Mut<'a> {
    /// Storage backing the matrix.
    pub buffer: &'a mut DeviceBufferF32,
    /// Index of the first `f32` of the matrix inside `buffer`.
    pub float_offset: usize,
    /// Stored row count.
    pub rows: usize,
    /// Stored column count.
    pub cols: usize,
    /// Leading dimension (≥ `cols`).
    pub ld: usize,
}

impl<'a> MatrixLayoutDeviceF32<'a> {
    /// Same as [`Self::with_float_offset`] with `float_offset == 0`.
    pub fn new(
        buffer: &'a DeviceBufferF32,
        rows: usize,
        cols: usize,
        ld: usize,
    ) -> Result<Self, ComputeError> {
        Self::with_float_offset(buffer, 0, rows, cols, ld)
    }

    /// Validates `(float_offset, rows, cols, ld)` against [`DeviceBufferF32::float_capacity`].
    pub fn with_float_offset(
        buffer: &'a DeviceBufferF32,
        float_offset: usize,
        rows: usize,
        cols: usize,
        ld: usize,
    ) -> Result<Self, ComputeError> {
        let end = device_matrix_exclusive_end(float_offset, rows, cols, ld)?;
        if end > buffer.float_capacity_checked()? {
            return Err(ComputeError::InvalidArgument(
                "device buffer too small for matrix layout and float_offset",
            ));
        }
        Ok(Self {
            buffer,
            float_offset,
            rows,
            cols,
            ld,
        })
    }

    /// Logical dimensions of `op(matrix)` for GEMM indexing.
    pub fn logical_dims(self, trans: BlasTranspose) -> (usize, usize) {
        match trans {
            BlasTranspose::NoTrans => (self.rows, self.cols),
            BlasTranspose::Trans => (self.cols, self.rows),
        }
    }
}

impl<'a> MatrixLayoutDeviceF32Mut<'a> {
    /// Same as [`Self::with_float_offset`] with `float_offset == 0`.
    pub fn new(
        buffer: &'a mut DeviceBufferF32,
        rows: usize,
        cols: usize,
        ld: usize,
    ) -> Result<Self, ComputeError> {
        Self::with_float_offset(buffer, 0, rows, cols, ld)
    }

    /// Same validation as [`MatrixLayoutDeviceF32::with_float_offset`].
    pub fn with_float_offset(
        buffer: &'a mut DeviceBufferF32,
        float_offset: usize,
        rows: usize,
        cols: usize,
        ld: usize,
    ) -> Result<Self, ComputeError> {
        MatrixLayoutDeviceF32::with_float_offset(buffer, float_offset, rows, cols, ld)?;
        Ok(Self {
            buffer,
            float_offset,
            rows,
            cols,
            ld,
        })
    }

    /// Logical dimensions of the stored matrix with optional transpose.
    pub fn logical_dims(&self, trans: BlasTranspose) -> (usize, usize) {
        MatrixLayoutDeviceF32 {
            buffer: &*self.buffer,
            float_offset: self.float_offset,
            rows: self.rows,
            cols: self.cols,
            ld: self.ld,
        }
        .logical_dims(trans)
    }
}

/// Allocate and copy `f32` data between host slices and [`DeviceBufferF32`].
pub trait DeviceMemF32: ComputeDevice {
    /// Allocate storage for `len` floats on this device.
    fn device_alloc_f32(&self, len: usize) -> Result<DeviceBufferF32, ComputeError>;

    /// `dst[dst_float_offset .. dst_float_offset + src.len()] <- src` (host to device).
    fn copy_host_to_device(
        &self,
        dst: &DeviceBufferF32,
        src: &[f32],
        dst_float_offset: usize,
    ) -> Result<(), ComputeError>;

    /// `dst <- src[src_float_offset .. src_float_offset + dst.len()]` (device to host).
    fn copy_device_to_host(
        &self,
        src: &DeviceBufferF32,
        dst: &mut [f32],
        src_float_offset: usize,
    ) -> Result<(), ComputeError>;
}

/// GEMM using matrices backed by [`DeviceBufferF32`].
pub trait BlasLevel3BuffersF32: DeviceMemF32 + BlasLevel3F32 {
    /// `C <- alpha * op(A) * op(B) + beta * C` using device-resident storage.
    fn gemm_f32_buffers(
        &self,
        trans_a: BlasTranspose,
        trans_b: BlasTranspose,
        alpha: f32,
        a: MatrixLayoutDeviceF32<'_>,
        b: MatrixLayoutDeviceF32<'_>,
        beta: f32,
        c: MatrixLayoutDeviceF32Mut<'_>,
    ) -> Result<(), ComputeError>;
}

impl DeviceBufferF32 {
    /// Number of `f32` slots in this allocation.
    ///
    /// For CPU buffers this still returns the real stored length even if the lock was poisoned,
    /// so callers do not see a misleading zero-capacity allocation.
    pub fn float_capacity(&self) -> usize {
        match self.0.as_ref() {
            DeviceBufferRepr::Cpu(v) => match v.read() {
                Ok(g) => g.len(),
                Err(poisoned) => poisoned.into_inner().len(),
            },
            DeviceBufferRepr::External(ext) => ext.float_capacity(),
        }
    }

    /// Returns true if `self` and `other` are the same allocation (same `Arc` identity).
    pub fn ptr_eq(&self, other: &DeviceBufferF32) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn from_cpu_vec(v: Vec<f32>) -> Self {
        Self(Arc::new(DeviceBufferRepr::Cpu(RwLock::new(v))))
    }

    /// Hidden constructor for backend crates that own non-CPU allocations.
    #[doc(hidden)]
    pub fn from_external(external: Arc<dyn ExternalDeviceBufferF32>) -> Self {
        Self(Arc::new(DeviceBufferRepr::External(external)))
    }

    fn float_capacity_checked(&self) -> Result<usize, ComputeError> {
        Ok(self.float_capacity())
    }

    pub(crate) fn cpu_read_vec(&self) -> Result<RwLockReadGuard<'_, Vec<f32>>, ComputeError> {
        match self.0.as_ref() {
            DeviceBufferRepr::Cpu(v) => v
                .read()
                .map_err(|_| ComputeError::Backend("CPU buffer lock poisoned".into())),
            DeviceBufferRepr::External(_) => Err(ComputeError::InvalidArgument(
                "expected CPU device buffer",
            )),
        }
    }

    pub(crate) fn cpu_write_vec(&self) -> Result<RwLockWriteGuard<'_, Vec<f32>>, ComputeError> {
        match self.0.as_ref() {
            DeviceBufferRepr::Cpu(v) => v
                .write()
                .map_err(|_| ComputeError::Backend("CPU buffer lock poisoned".into())),
            DeviceBufferRepr::External(_) => Err(ComputeError::InvalidArgument(
                "expected CPU device buffer",
            )),
        }
    }

    /// Hidden downcast helper for backend crates.
    #[doc(hidden)]
    pub fn external_as<T: ExternalDeviceBufferF32 + 'static>(&self) -> Option<&T> {
        match self.0.as_ref() {
            DeviceBufferRepr::External(ext) => ext.as_any().downcast_ref::<T>(),
            DeviceBufferRepr::Cpu(_) => None,
        }
    }
}

#[cfg(feature = "backend_cpu_simd")]
impl DeviceMemF32 for CpuSimdDevice {
    fn device_alloc_f32(&self, len: usize) -> Result<DeviceBufferF32, ComputeError> {
        if len == 0 {
            return Err(ComputeError::InvalidArgument(
                "device_alloc_f32 len must be > 0",
            ));
        }
        Ok(DeviceBufferF32::from_cpu_vec(vec![0f32; len]))
    }

    fn copy_host_to_device(
        &self,
        dst: &DeviceBufferF32,
        src: &[f32],
        dst_float_offset: usize,
    ) -> Result<(), ComputeError> {
        let mut g = dst.cpu_write_vec()?;
        let end = dst_float_offset
            .checked_add(src.len())
            .ok_or(ComputeError::InvalidArgument("copy overflow"))?;
        if end > g.len() {
            return Err(ComputeError::InvalidArgument(
                "copy_host_to_device: dst slice out of range",
            ));
        }
        g[dst_float_offset..end].copy_from_slice(src);
        Ok(())
    }

    fn copy_device_to_host(
        &self,
        src: &DeviceBufferF32,
        dst: &mut [f32],
        src_float_offset: usize,
    ) -> Result<(), ComputeError> {
        let g = src.cpu_read_vec()?;
        let end = src_float_offset
            .checked_add(dst.len())
            .ok_or(ComputeError::InvalidArgument("copy overflow"))?;
        if end > g.len() {
            return Err(ComputeError::InvalidArgument(
                "copy_device_to_host: src range out of range",
            ));
        }
        dst.copy_from_slice(&g[src_float_offset..end]);
        Ok(())
    }
}

#[cfg(feature = "backend_cpu_simd")]
impl BlasLevel3BuffersF32 for CpuSimdDevice {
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
        if a.buffer.ptr_eq(c.buffer) || b.buffer.ptr_eq(c.buffer) {
            return Err(ComputeError::InvalidArgument(
                "CPU gemm_f32_buffers: C must use a different buffer than A or B",
            ));
        }
        if a.buffer.ptr_eq(b.buffer) {
            return Err(ComputeError::InvalidArgument(
                "CPU gemm_f32_buffers: A and B must use different buffers",
            ));
        }
        let ag = a.buffer.cpu_read_vec()?;
        let bg = b.buffer.cpu_read_vec()?;
        let la = MatrixLayoutF32::new(
            ag.get(a.float_offset..)
                .ok_or(ComputeError::InvalidArgument(
                    "A float_offset out of buffer range",
                ))?,
            a.rows,
            a.cols,
            a.ld,
        )?;
        let lb = MatrixLayoutF32::new(
            bg.get(b.float_offset..)
                .ok_or(ComputeError::InvalidArgument(
                    "B float_offset out of buffer range",
                ))?,
            b.rows,
            b.cols,
            b.ld,
        )?;
        let mut cg = c.buffer.cpu_write_vec()?;
        let c_layout = MatrixLayoutF32Mut::new(
            cg.get_mut(c.float_offset..)
                .ok_or(ComputeError::InvalidArgument(
                    "C float_offset out of buffer range",
                ))?,
            c.rows,
            c.cols,
            c.ld,
        )?;
        BlasLevel3F32::gemm_f32(self, trans_a, trans_b, alpha, la, lb, beta, c_layout)
    }
}
