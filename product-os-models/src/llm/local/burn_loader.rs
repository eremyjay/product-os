//! Model loading utilities for Burn backend.
//!
//! This module provides functionality to load models from various formats
//! and convert them to Burn tensor representations compatible with the
//! Candle backend.

#[cfg(feature = "burn-backend")]
use candle_core::{Device as CandleDevice, Error, Tensor as CandleTensor};

#[cfg(feature = "burn-backend")]
use burn::tensor::{backend::Backend, Shape, Tensor as BurnTensor, TensorData};

#[cfg(feature = "burn-backend")]
use crate::llm::parameters::Parameters;

/// Converts a Candle tensor to a Burn tensor.
///
/// This function performs a conversion by extracting data from the Candle tensor
/// and creating a new Burn tensor with the same data and shape.
///
/// # Arguments
///
/// * `candle_tensor` - The source Candle tensor
/// * `device` - The Burn device to place the tensor on
///
/// # Returns
///
/// A Burn tensor with the same data and shape
///
/// # Errors
///
/// Returns an error if the tensor conversion fails
#[cfg(feature = "burn-backend")]
pub fn candle_tensor_to_burn<B: Backend>(
    candle_tensor: &CandleTensor,
    device: &B::Device,
) -> Result<BurnTensor<B, 2>, Error> {
    // Get the shape of the Candle tensor
    let shape = candle_tensor.shape();
    let dims = shape.dims();

    // Only support 2D tensors for now (most common case for inference)
    if dims.len() != 2 {
        return Err(Error::msg(format!(
            "Currently only 2D tensors are supported for Burn conversion, got shape: {:?}",
            dims
        )));
    }

    // Extract data as f32 (Burn's primary type)
    let data_vec = candle_tensor
        .to_vec2::<f32>()
        .map_err(|e| Error::msg(format!("Failed to extract tensor data: {}", e)))?;

    // Flatten the 2D vector for Burn
    let flat_data: Vec<f32> = data_vec.into_iter().flatten().collect();

    // Create Burn tensor from the flattened data
    let burn_shape = Shape::new([dims[0], dims[1]]);
    let data = TensorData::new(flat_data, burn_shape);

    Ok(BurnTensor::from_data(
        data.convert::<B::FloatElem>(),
        device,
    ))
}

/// Converts a Burn tensor to a Candle tensor.
///
/// This function performs the reverse conversion from Burn to Candle format.
///
/// # Arguments
///
/// * `burn_tensor` - The source Burn tensor
/// * `device` - The Candle device to place the tensor on
///
/// # Returns
///
/// A Candle tensor with the same data and shape
///
/// # Errors
///
/// Returns an error if the tensor conversion fails
#[cfg(feature = "burn-backend")]
pub fn burn_tensor_to_candle<B: Backend>(
    burn_tensor: &BurnTensor<B, 2>,
    device: &CandleDevice,
) -> Result<CandleTensor, Error> {
    // Get the shape of the Burn tensor
    let shape = burn_tensor.shape();
    let dims = shape.dims;

    // Extract data from Burn tensor
    let data: TensorData = burn_tensor.to_data();
    let flat_data: Vec<f32> = data.to_vec::<f32>().unwrap_or_else(|_| {
        // If conversion fails, try to get the data another way
        vec![]
    });

    if flat_data.is_empty() {
        return Err(Error::msg("Failed to extract data from Burn tensor"));
    }

    // Create Candle tensor from the data
    // Reshape the flat vector into the original 2D shape
    CandleTensor::from_vec(flat_data, (dims[0], dims[1]), device)
}

/// Loads a model from SafeTensors format into Burn format.
///
/// This function reads SafeTensors files and creates Burn-compatible
/// tensor representations.
///
/// # Arguments
///
/// * `params` - Model parameters including paths and configuration
/// * `device` - The Burn device to load the model onto
///
/// # Returns
///
/// A tuple containing the model weights as Burn tensors
///
/// # Errors
///
/// Returns an error if:
/// - The SafeTensors files cannot be read
/// - The tensor conversion fails
/// - The model format is invalid
///
/// # Note
///
/// Loaded SafeTensors model weights organised by tensor name.
#[cfg(feature = "burn-backend")]
pub struct SafeTensorWeights<B: Backend> {
    /// Map of tensor name to 2-D Burn tensor.
    pub tensors: std::collections::HashMap<String, BurnTensor<B, 2>>,
}

/// Load SafeTensors model files and convert them to Burn tensors.
///
/// Reads `.safetensors` files from the model directory, parses tensor
/// metadata, and converts each tensor via the Candle bridge.
#[cfg(feature = "burn-backend")]
pub fn load_safetensors_to_burn<B: Backend>(
    params: &Parameters,
    device: &B::Device,
) -> Result<SafeTensorWeights<B>, Error> {
    let model_dir = params
        .root_path
        .as_deref()
        .ok_or_else(|| Error::msg("Model directory is required"))?;
    if !model_dir.exists() {
        return Err(Error::msg(format!(
            "Model directory does not exist: {}",
            model_dir.display()
        )));
    }

    let mut safetensor_files: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(model_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("safetensors") {
                safetensor_files.push(path);
            }
        }
    }
    if safetensor_files.is_empty() {
        return Err(Error::msg(format!(
            "No .safetensors files found in {}",
            model_dir.display()
        )));
    }

    safetensor_files.sort();

    let mut tensors = std::collections::HashMap::new();
    let candle_device = CandleDevice::Cpu;

    for file_path in &safetensor_files {
        let data = std::fs::read(file_path)
            .map_err(|e| Error::msg(format!("Failed to read {}: {e}", file_path.display())))?;

        let st = candle_core::safetensors::SliceSafetensors::new(&data).map_err(|e| {
            Error::msg(format!(
                "Failed to parse safetensors {}: {e}",
                file_path.display()
            ))
        })?;

        for (name, view) in st.tensors() {
            let shape = view.shape();
            // Only load 2-D weight tensors (skip biases/1-D and higher-rank)
            if shape.len() != 2 {
                continue;
            }
            let candle_t = CandleTensor::from_raw_buffer(
                view.data(),
                view.dtype()
                    .try_into()
                    .map_err(|e: candle_core::Error| Error::msg(e.to_string()))?,
                &shape,
                &candle_device,
            )?
            .to_dtype(candle_core::DType::F32)?;

            let burn_t = candle_tensor_to_burn::<B>(&candle_t, device)?;
            tensors.insert(name.to_string(), burn_t);
        }
    }

    tracing::info!(
        "Loaded {} 2-D tensors from {} safetensors file(s)",
        tensors.len(),
        safetensor_files.len()
    );
    Ok(SafeTensorWeights { tensors })
}

#[cfg(feature = "burn-backend")]
#[cfg(test)]
mod tests {
    use super::*;

    use burn_ndarray::NdArray;

    #[test]
    fn test_candle_to_burn_tensor_conversion_2d() {
        let candle_device = CandleDevice::Cpu;
        let data = vec![1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0];
        let candle_tensor = CandleTensor::from_vec(data.clone(), (2, 3), &candle_device).unwrap();

        let burn_device = <NdArray as Backend>::Device::default();
        let result = candle_tensor_to_burn::<NdArray>(&candle_tensor, &burn_device);

        assert!(result.is_ok());

        if let Ok(burn_tensor) = result {
            let shape = burn_tensor.shape();
            assert_eq!(shape.dims[0], 2);
            assert_eq!(shape.dims[1], 3);
        }
    }

    #[test]
    fn test_candle_to_burn_tensor_wrong_dims() {
        let candle_device = CandleDevice::Cpu;
        let data = vec![1.0f32, 2.0, 3.0];
        let candle_tensor = CandleTensor::from_vec(data, 3, &candle_device).unwrap();

        let burn_device = <NdArray as Backend>::Device::default();
        let result = candle_tensor_to_burn::<NdArray>(&candle_tensor, &burn_device);

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("only 2D tensors"));
    }

    #[test]
    fn test_burn_to_candle_tensor_conversion() {
        let burn_device = <NdArray as Backend>::Device::default();
        let data = vec![1.0f32, 2.0, 3.0, 4.0];
        let shape = Shape::new([2, 2]);
        let tensor_data = TensorData::new(data.clone(), shape);
        let burn_tensor: BurnTensor<NdArray, 2> = BurnTensor::from_data(
            tensor_data.convert::<<NdArray as Backend>::FloatElem>(),
            &burn_device,
        );

        let candle_device = CandleDevice::Cpu;
        let result = burn_tensor_to_candle(&burn_tensor, &candle_device);

        assert!(result.is_ok());

        if let Ok(candle_tensor) = result {
            let shape = candle_tensor.shape();
            assert_eq!(shape.dims(), &[2, 2]);
        }
    }

    #[test]
    fn test_round_trip_conversion() {
        let candle_device = CandleDevice::Cpu;
        let original_data = vec![1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0];
        let original_tensor =
            CandleTensor::from_vec(original_data.clone(), (2, 3), &candle_device).unwrap();

        let burn_device = <NdArray as Backend>::Device::default();
        let burn_tensor = candle_tensor_to_burn::<NdArray>(&original_tensor, &burn_device).unwrap();
        let result_tensor = burn_tensor_to_candle(&burn_tensor, &candle_device).unwrap();

        assert_eq!(original_tensor.shape().dims(), result_tensor.shape().dims());
    }

    #[test]
    fn test_safetensors_loader_missing_dir() {
        use crate::llm::model::ModelDefinition;

        let model_def = ModelDefinition {
            name: "test".to_string(),
            base_repo: None,
            model_repo: "test/repo".to_string(),
            revision: None,
            gg_filename: "model.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "test".to_string(),
        };

        let params = Parameters::new(model_def);
        let burn_device = <NdArray as Backend>::Device::default();

        let result = load_safetensors_to_burn::<NdArray>(&params, &burn_device);
        assert!(result.is_err());
        // Non-existent directory should produce a clear error
        let msg = result.unwrap_err().to_string();
        assert!(msg.contains("does not exist") || msg.contains("No .safetensors"));
    }
}
