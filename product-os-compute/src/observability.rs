//! Opt-in timing for host-selected compute boundaries.

use crate::runtime::{
    BlasLevel3F32, BlasTranspose, ComputeDevice, ComputeError, DeviceInfo, DeviceVendor,
    MatrixLayoutF32, MatrixLayoutF32Mut, VectorAddF32,
};
use product_os_log_trace::{
    DetailLevel, Event, EventCode, EventDescriptor, EventField, EventOutcome, FieldDescriptor,
    FieldValue, LogTrace,
};
use std::time::Instant;

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "backend",
        &["cpu", "nvidia", "apple", "amd", "google", "unknown"],
        "Device vendor category.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "operation",
        &[
            "initialize",
            "synchronize",
            "vector",
            "matrix",
            "transfer",
            "dispatch",
        ],
        "Local compute boundary.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed host call time, which may precede device completion.",
    )
    .required(),
];
static COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.compute.operation.completed"),
    "Compute operation returned",
    "The host call returned successfully. Asynchronous device work may remain.",
    FIELDS,
)
.with_outcome(EventOutcome::Completed);
static FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.compute.operation.failed"),
    "Compute operation failed",
    "The host call returned an error.",
    FIELDS,
)
.with_outcome(EventOutcome::Failed);

/// A bounded category for a measured compute operation.
#[derive(Clone, Copy, Debug)]
pub enum Operation {
    /// Device initialization.
    Initialize,
    /// Wait for submitted work.
    Synchronize,
    /// Vector operations.
    Vector,
    /// Matrix operations.
    Matrix,
    /// Host/device memory transfer.
    Transfer,
    /// Other device dispatch.
    Dispatch,
}

fn backend(vendor: DeviceVendor) -> &'static str {
    match vendor {
        DeviceVendor::Cpu => "cpu",
        DeviceVendor::Nvidia => "nvidia",
        DeviceVendor::Apple => "apple",
        DeviceVendor::Amd => "amd",
        DeviceVendor::Google => "google",
        DeviceVendor::Unknown => "unknown",
    }
}

/// Measure a host call without recording input buffers or device names.
pub fn measure<T, E>(
    trace: &LogTrace,
    vendor: DeviceVendor,
    operation: Operation,
    call: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let started = Instant::now();
    let result = call();
    let descriptor = if result.is_ok() { &COMPLETED } else { &FAILED };
    if trace.enabled(descriptor, DetailLevel::Standard) {
        let operation = match operation {
            Operation::Initialize => "initialize",
            Operation::Synchronize => "synchronize",
            Operation::Vector => "vector",
            Operation::Matrix => "matrix",
            Operation::Transfer => "transfer",
            Operation::Dispatch => "dispatch",
        };
        let fields = [
            EventField::new("backend", FieldValue::Code(backend(vendor))),
            EventField::new("operation", FieldValue::Code(operation)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
            ),
        ];
        let _ = trace.emit(&Event::new(descriptor, &fields));
    }
    result
}

/// A device wrapper for synchronization, vector addition and matrix multiplication.
pub struct ObservedDevice<D> {
    device: D,
    vendor: DeviceVendor,
    trace: LogTrace,
}

impl<D: ComputeDevice> ObservedDevice<D> {
    /// Wrap a device with a consumer-owned hook.
    pub fn new(device: D, trace: LogTrace) -> Self {
        let vendor = device.info().vendor;
        Self {
            device,
            vendor,
            trace,
        }
    }

    /// Access the underlying device for operations outside the wrapper.
    pub fn inner(&self) -> &D {
        &self.device
    }
}

impl<D: ComputeDevice> ComputeDevice for ObservedDevice<D> {
    fn info(&self) -> DeviceInfo {
        self.device.info()
    }
    fn synchronize(&self) -> Result<(), ComputeError> {
        measure(&self.trace, self.vendor, Operation::Synchronize, || {
            self.device.synchronize()
        })
    }
}

impl<D: VectorAddF32> VectorAddF32 for ObservedDevice<D> {
    fn vector_add_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError> {
        measure(&self.trace, self.vendor, Operation::Vector, || {
            self.device.vector_add_f32(a, b, out)
        })
    }
}

impl<D: BlasLevel3F32> BlasLevel3F32 for ObservedDevice<D> {
    fn gemm_f32(
        &self,
        trans_a: BlasTranspose,
        trans_b: BlasTranspose,
        alpha: f32,
        a: MatrixLayoutF32<'_>,
        b: MatrixLayoutF32<'_>,
        beta: f32,
        c: MatrixLayoutF32Mut<'_>,
    ) -> Result<(), ComputeError> {
        measure(&self.trace, self.vendor, Operation::Matrix, || {
            self.device.gemm_f32(trans_a, trans_b, alpha, a, b, beta, c)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{
        tracing::{product_os_server_default_policy, validate_policy_coverage},
        EmitError, EventHook,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Capture(Mutex<Vec<&'static str>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            self.0.lock().unwrap().push(event.descriptor.code.as_str());
            Ok(())
        }
    }
    #[test]
    fn measures_success_and_failure_without_changing_results() {
        for descriptor in [&COMPLETED, &FAILED] {
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        assert_eq!(
            measure(&trace, DeviceVendor::Cpu, Operation::Initialize, || Ok::<
                _,
                (),
            >(
                3
            )),
            Ok(3)
        );
        assert_eq!(
            measure(&trace, DeviceVendor::Nvidia, Operation::Dispatch, || Err::<
                (),
                _,
            >(
                4
            )),
            Err(4)
        );
        assert_eq!(
            *capture.0.lock().unwrap(),
            [COMPLETED.code.as_str(), FAILED.code.as_str()]
        );
    }
}
