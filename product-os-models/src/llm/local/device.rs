use candle_core::utils::{cuda_is_available, metal_is_available};
use candle_core::{Device, Error};

pub fn device(cpu: bool) -> Result<Device, Error> {
    if cpu {
        tracing::info!("Using cpu");
        Ok(Device::Cpu)
    } else if cuda_is_available() {
        tracing::info!("Using cuda");
        Ok(Device::new_cuda(0)?)
    } else if metal_is_available() {
        tracing::info!("Using metal");
        Ok(Device::new_metal(0)?)
    } else {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            tracing::info!(
                "Running on CPU, to run on GPU(metal), build this example with `--features metal`"
            );
        }
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        {
            tracing::info!(
                "Running on CPU, to run on GPU, build this example with `--features cuda`"
            );
        }
        Ok(Device::Cpu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_device_cpu_forced() {
        let result = device(true);
        assert!(result.is_ok());

        let dev = result.unwrap();
        assert!(dev.is_cpu());
    }

    #[test]
    fn test_device_returns_valid_device() {
        // Test that device function returns a valid device
        // On CPU systems, this will return CPU
        // On GPU systems, this will return GPU (cuda/metal)
        let result = device(false);
        assert!(result.is_ok());

        let dev = result.unwrap();
        // Just verify we got a valid device, don't assert which one
        // since it depends on the hardware running the test
        assert!(dev.is_cpu() || dev.is_cuda() || dev.is_metal());
    }

    #[test]
    fn test_device_cpu_always_works() {
        // CPU should always be available
        let result = device(true);
        assert!(result.is_ok());
    }
}
