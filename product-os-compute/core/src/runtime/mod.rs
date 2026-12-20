//! Portable compute runtime: shared errors, device metadata, and traits.
//!
//! Concrete backends under [`crate::backend`] implement these traits for CPU, CUDA, Metal, etc.
//!
//! Internally this crate is split into `device`, `error`, `info`, `layout`, and `ops` submodules; the
//! public surface is the re-exports below ([`ComputeDevice`], [`ComputeError`], [`DeviceInfo`],
//! [`MatrixLayoutF32`], [`BlasTranspose`], vector / elementwise / reduction / BLAS traits, etc.).

mod device;
mod error;
mod info;
mod layout;
mod ops;

pub use device::{ComputeDevice, VectorAddF32};
pub use error::ComputeError;
pub use info::{Capabilities, DeviceInfo, DeviceVendor};
pub use layout::{BlasTranspose, MatrixLayoutF32, MatrixLayoutF32Mut};
pub use ops::{
    BlasLevel1F32, BlasLevel2F32, BlasLevel3F32, ElementwiseBinaryF32, ElementwiseUnaryF32,
    ReductionF32,
};
