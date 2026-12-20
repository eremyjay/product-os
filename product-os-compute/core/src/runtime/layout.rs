//! Row-major dense matrix layout for BLAS-style operations.

use crate::runtime::ComputeError;

/// Transpose flag for `op(A)` in GEMV/GEMM (`NoTrans` = use storage as-is).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlasTranspose {
    /// Use matrix as stored: logical shape is `rows × cols`.
    NoTrans,
    /// Use transpose of storage: logical shape is `cols × rows`.
    Trans,
}

/// Immutable row-major `f32` matrix view: entry `(i, j)` is `data[i * ld + j]`.
///
/// `ld` (leading dimension) must be at least `cols`. Storage must cover
/// `(rows - 1) * ld + cols` elements.
#[derive(Clone, Copy, Debug)]
pub struct MatrixLayoutF32<'a> {
    /// Backing slice.
    pub data: &'a [f32],
    /// Number of rows in storage.
    pub rows: usize,
    /// Number of columns in storage.
    pub cols: usize,
    /// Leading dimension (distance between column `0` of consecutive rows).
    pub ld: usize,
}

/// Mutable row-major `f32` matrix view (same indexing as [`MatrixLayoutF32`]).
#[derive(Debug)]
pub struct MatrixLayoutF32Mut<'a> {
    /// Backing slice.
    pub data: &'a mut [f32],
    /// Number of rows in storage.
    pub rows: usize,
    /// Number of columns in storage.
    pub cols: usize,
    /// Leading dimension (≥ `cols`).
    pub ld: usize,
}

impl<'a> MatrixLayoutF32<'a> {
    /// Validates layout and returns the view, or [`ComputeError::InvalidArgument`].
    pub fn new(
        data: &'a [f32],
        rows: usize,
        cols: usize,
        ld: usize,
    ) -> Result<Self, ComputeError> {
        if ld < cols {
            return Err(ComputeError::InvalidArgument(
                "leading dimension ld must be >= cols",
            ));
        }
        let need = if rows == 0 || cols == 0 {
            0usize
        } else {
            (rows - 1)
                .checked_mul(ld)
                .and_then(|x| x.checked_add(cols))
                .ok_or(ComputeError::InvalidArgument("matrix dimensions overflow"))?
        };
        if need > data.len() {
            return Err(ComputeError::InvalidArgument(
                "data slice too small for rows, cols, and ld",
            ));
        }
        Ok(Self {
            data,
            rows,
            cols,
            ld,
        })
    }

    /// Row-major contiguous layout (`ld == cols`).
    pub fn contiguous(data: &'a [f32], rows: usize, cols: usize) -> Result<Self, ComputeError> {
        Self::new(data, rows, cols, cols)
    }

    /// Logical row and column count after applying `trans` to this storage.
    pub fn logical_dims(self, trans: BlasTranspose) -> (usize, usize) {
        match trans {
            BlasTranspose::NoTrans => (self.rows, self.cols),
            BlasTranspose::Trans => (self.cols, self.rows),
        }
    }

    /// Row-major storage index for stored position `(row, col)`.
    #[inline]
    pub fn index(self, row: usize, col: usize) -> usize {
        row * self.ld + col
    }

    /// Value at logical `(i, j)` for `op(self)` where `op` is given by `trans`.
    pub fn logical_at(self, trans: BlasTranspose, i: usize, j: usize) -> f32 {
        match trans {
            BlasTranspose::NoTrans => self.data[self.index(i, j)],
            BlasTranspose::Trans => self.data[self.index(j, i)],
        }
    }
}

impl<'a> MatrixLayoutF32Mut<'a> {
    /// Same validation as [`MatrixLayoutF32::new`].
    pub fn new(
        data: &'a mut [f32],
        rows: usize,
        cols: usize,
        ld: usize,
    ) -> Result<Self, ComputeError> {
        MatrixLayoutF32::new(data, rows, cols, ld)?;
        Ok(Self {
            data,
            rows,
            cols,
            ld,
        })
    }

    /// Contiguous row-major (`ld == cols`).
    pub fn contiguous(data: &'a mut [f32], rows: usize, cols: usize) -> Result<Self, ComputeError> {
        Self::new(data, rows, cols, cols)
    }

    /// Logical dimensions after `trans`.
    pub fn logical_dims(&self, trans: BlasTranspose) -> (usize, usize) {
        MatrixLayoutF32 {
            data: self.data,
            rows: self.rows,
            cols: self.cols,
            ld: self.ld,
        }
        .logical_dims(trans)
    }

    #[inline]
    fn index(&self, row: usize, col: usize) -> usize {
        row * self.ld + col
    }

    /// Logical `(i, j)` for `op(self)`.
    pub fn logical_at(&self, trans: BlasTranspose, i: usize, j: usize) -> f32 {
        MatrixLayoutF32 {
            data: self.data,
            rows: self.rows,
            cols: self.cols,
            ld: self.ld,
        }
        .logical_at(trans, i, j)
    }

    /// In-place update at logical `(i, j)` for `op(self)`.
    pub fn logical_set(&mut self, trans: BlasTranspose, i: usize, j: usize, v: f32) {
        match trans {
            BlasTranspose::NoTrans => {
                let ix = self.index(i, j);
                self.data[ix] = v;
            }
            BlasTranspose::Trans => {
                let ix = self.index(j, i);
                self.data[ix] = v;
            }
        }
    }
}
