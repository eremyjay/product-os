use crate::llm::model::ModelDefinition;
use candle_core::quantized::{ggml_file, gguf_file};
use candle_core::{DType, Device, Error};
use candle_nn::VarBuilder;
use std::fs::File;
use std::path::{Path, PathBuf};
use tokenizers::{tokenizer, Tokenizer};

pub fn get_path_local_config(root_path: &Option<PathBuf>) -> Result<PathBuf, Error> {
    let mut path = match root_path {
        Some(root_path) => root_path.to_owned(),
        None => PathBuf::from("./"),
    };

    // Load config
    path.push(std::path::PathBuf::from("config.json"));
    Ok(path)
}

#[cfg(any())]
pub fn get_path_remote_config(model: &ModelDefinition) -> Result<PathBuf, Error> {
    match get_hf_repo(model, HFRepoKind::Config) {
        Ok(repo) => {
            let path = repo.get("config.json").map_err(Error::msg)?;
            Ok(path)
        }
        Err(e) => Err(e),
    }
}

pub fn load_local_tokenizer(root_path: &Option<PathBuf>) -> Result<tokenizer::Tokenizer, Error> {
    let mut path = match root_path {
        Some(root_path) => root_path.to_owned(),
        None => PathBuf::from("./"),
    };

    // Load tokenizer
    path.push(std::path::PathBuf::from("tokenizer.json"));

    Tokenizer::from_file(path).map_err(Error::msg)
}

/// Load `tokenizer.json` from `root_path`, or from `tokenizer_path` when set (absolute or relative path).
pub fn load_local_tokenizer_with_path(
    root_path: &Option<PathBuf>,
    tokenizer_path: Option<&std::path::Path>,
) -> Result<tokenizer::Tokenizer, Error> {
    match tokenizer_path {
        Some(p) => Tokenizer::from_file(p).map_err(Error::msg),
        None => load_local_tokenizer(root_path),
    }
}

#[cfg(any())]
pub fn load_remote_tokenizer(model: &ModelDefinition) -> Result<tokenizer::Tokenizer, Error> {
    match get_hf_repo(model, HFRepoKind::Config) {
        Ok(repo) => {
            let tokenizer_filename = repo.get("tokenizer.json").map_err(Error::msg)?;
            Tokenizer::from_file(tokenizer_filename).map_err(Error::msg)
        }
        Err(e) => Err(e),
    }
}

/// Resolves paths to local `.safetensors` weight files: reads `model.safetensors.index.json` when
/// present and openable, otherwise assumes a single `model.safetensors` in `root`.
fn local_safetensor_paths(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let index_path = root.join("model.safetensors.index.json");
    let names: std::collections::HashSet<String> = match File::open(&index_path).map_err(Error::msg)
    {
        Ok(json_file) => {
            let json: serde_json::Value =
                serde_json::from_reader(json_file).map_err(Error::wrap)?;

            let weight_map = match json.get("weight_map") {
                None => candle_core::bail!("no weight map in {:?}", index_path),
                Some(serde_json::Value::Object(map)) => map,
                Some(_) => candle_core::bail!("weight map in {:?} is not a map", index_path),
            };

            let mut files = std::collections::HashSet::new();
            for value in weight_map.values() {
                if let Some(file) = value.as_str() {
                    files.insert(file.to_string());
                }
            }
            files
        }
        Err(_) => std::collections::HashSet::from(["model.safetensors".to_string()]),
    };

    let mut paths: Vec<PathBuf> = names.into_iter().map(|v| root.join(v)).collect();
    paths.sort();
    Ok(paths)
}

pub fn load_local_safetensors<'a>(
    root_path: &Option<PathBuf>,
    _model: &ModelDefinition,
    dtype: DType,
    device: &Device,
) -> Result<VarBuilder<'a>, Error> {
    let root = match root_path {
        Some(root_path) => root_path.to_owned(),
        None => PathBuf::from("./"),
    };

    let safetensors_files = local_safetensor_paths(&root)?;

    // SAFETY: `from_mmaped_safetensors` requires that the files are not modified
    // while the resulting tensors are alive. This is upheld because the VarBuilder
    // owns the mmap and the files are read-only model weight files.
    let vb = unsafe { VarBuilder::from_mmaped_safetensors(&safetensors_files, dtype, device)? };

    Ok(vb)
}

pub fn load_local_gguf(
    root_path: &Option<PathBuf>,
    model: &ModelDefinition,
) -> Result<gguf_file::Content, Error> {
    let mut path = match root_path {
        Some(root_path) => root_path.to_owned(),
        None => PathBuf::from("./"),
    };
    path.push(PathBuf::from(model.model_gg_name()));

    let mut file = File::open(&path)?;

    let model = gguf_file::Content::read(&mut file).map_err(|e| e.with_path(path))?;
    Ok(model)
}

#[cfg(any())]
pub fn load_remote_gguf(model: &ModelDefinition) -> Result<gguf_file::Content, Error> {
    match get_hf_repo(model, HFRepoKind::Model) {
        Ok(repo) => {
            let file_path = repo.get(model.model_gg_name()).map_err(Error::msg)?;
            let mut file = File::open(&file_path)?;

            let model = gguf_file::Content::read(&mut file).map_err(|e| e.with_path(file_path))?;
            Ok(model)
        }
        Err(e) => Err(e),
    }
}

pub fn load_local_ggml(
    root_path: &Option<PathBuf>,
    model: &ModelDefinition,
    device: &Device,
) -> Result<ggml_file::Content, Error> {
    let mut path = match root_path {
        Some(root_path) => root_path.to_owned(),
        None => PathBuf::from("./"),
    };
    path.push(PathBuf::from(model.model_gg_name()));

    let mut file = File::open(&path)?;

    let model = ggml_file::Content::read(&mut file, device).map_err(|e| e.with_path(path))?;
    Ok(model)
}

#[cfg(any())]
pub fn load_remote_ggml(
    model: &ModelDefinition,
    device: &Device,
) -> Result<ggml_file::Content, Error> {
    match get_hf_repo(model, HFRepoKind::Model) {
        Ok(repo) => {
            let file_path = repo.get(model.model_gg_name()).map_err(Error::msg)?;
            let mut file = File::open(&file_path)?;

            let model =
                ggml_file::Content::read(&mut file, device).map_err(|e| e.with_path(file_path))?;
            Ok(model)
        }
        Err(e) => Err(e),
    }
}

pub fn get_local_gg(root_path: &Option<PathBuf>, model: &ModelDefinition) -> Result<File, Error> {
    let mut path = match root_path {
        Some(root_path) => root_path.to_owned(),
        None => PathBuf::from("./"),
    };
    path.push(PathBuf::from(model.model_gg_name()));

    let file = File::open(&path)?;
    Ok(file)
}

#[cfg(any())]
pub fn get_remote_gg(model: &ModelDefinition) -> Result<File, Error> {
    match get_hf_repo(model, HFRepoKind::Model) {
        Ok(repo) => {
            let file_path = repo.get(model.model_gg_name()).map_err(Error::msg)?;
            let file = File::open(&file_path)?;
            Ok(file)
        }
        Err(e) => Err(e),
    }
}

#[cfg(any())]
enum HFRepoKind {
    Model,
    Config,
}

#[cfg(any())]
fn get_hf_repo(
    model: &ModelDefinition,
    kind: HFRepoKind,
) -> Result<hf_hub::api::sync::ApiRepo, Error> {
    let repo_name = match kind {
        HFRepoKind::Model => model.model_hf_repo_name(),
        HFRepoKind::Config => model.tokenizer_hf_repo_name(),
    };
    let revision = model.model_hf_revision();

    let api = hf_hub::api::sync::Api::new().map_err(Error::msg)?;
    let repo = api.repo(hf_hub::Repo::with_revision(
        repo_name.to_string(),
        hf_hub::RepoType::Model,
        revision.to_string(),
    ));

    Ok(repo)
}

#[cfg(any())]
pub fn load_remote_safetensors<'a>(
    model: &ModelDefinition,
    dtype: DType,
    device: &Device,
) -> Result<VarBuilder<'a>, Error> {
    let safetensors_files = match get_hf_repo(model, HFRepoKind::Config) {
        Ok(repo) => {
            let mut safetensors_files = std::collections::HashSet::new();

            match repo.get("model.safetensors.index.json").map_err(Error::msg) {
                Ok(json_file_path) => {
                    let json_file = File::open(json_file_path)?;
                    let json: serde_json::Value =
                        serde_json::from_reader(&json_file).map_err(Error::msg)?;

                    let weight_map = match json.get("weight_map") {
                        None => candle_core::bail!("no weight map in {json_file:?}"),
                        Some(serde_json::Value::Object(map)) => map,
                        Some(_) => candle_core::bail!("weight map in {json_file:?} is not a map"),
                    };

                    for value in weight_map.values() {
                        if let Some(file) = value.as_str() {
                            safetensors_files.insert(file.to_string());
                        }
                    }
                }
                Err(_e) => {
                    safetensors_files.insert("model.safetensors".to_string());
                }
            };

            safetensors_files
        }
        Err(e) => return Err(e),
    };

    match get_hf_repo(model, HFRepoKind::Model) {
        Ok(repo) => {
            let safetensors_files = safetensors_files
                .iter()
                .map(|v| repo.get(v).map_err(Error::wrap))
                .collect::<Result<Vec<_>, Error>>()?;

            // SAFETY: `from_mmaped_safetensors` requires that the files are not modified
            // while the resulting tensors are alive. This is upheld because the VarBuilder
            // owns the mmap and the files are read-only model weight files from HF Hub.
            let vb =
                unsafe { VarBuilder::from_mmaped_safetensors(&safetensors_files, dtype, device)? };

            Ok(vb)
        }
        Err(e) => Err(e),
    }
}

pub fn format_size(size_in_bytes: usize) -> String {
    if size_in_bytes < 1_000 {
        format!("{}B", size_in_bytes)
    } else if size_in_bytes < 1_000_000 {
        format!("{:.2}KB", size_in_bytes as f64 / 1e3)
    } else if size_in_bytes < 1_000_000_000 {
        format!("{:.2}MB", size_in_bytes as f64 / 1e6)
    } else {
        format!("{:.2}GB", size_in_bytes as f64 / 1e9)
    }
}

#[cfg(test)]
mod local_safetensor_paths_tests {
    use super::local_safetensor_paths;
    use std::fs::File;
    use std::io::Write;

    #[test]
    fn index_json_dedupes_shard_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let index = serde_json::json!({
            "weight_map": {
                "w1": "shard-00002-of-00003.safetensors",
                "w2": "shard-00001-of-00003.safetensors",
                "w3": "shard-00001-of-00003.safetensors"
            }
        });
        let mut f = File::create(root.join("model.safetensors.index.json")).expect("index");
        write!(f, "{}", index).expect("write");
        let paths = local_safetensor_paths(root).expect("paths");
        assert_eq!(paths.len(), 2);
        let names: Vec<_> = paths
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect();
        assert!(names.contains(&"shard-00001-of-00003.safetensors"));
        assert!(names.contains(&"shard-00002-of-00003.safetensors"));
    }

    #[test]
    fn missing_index_defaults_to_model_safetensors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = local_safetensor_paths(dir.path()).expect("paths");
        assert_eq!(paths.len(), 1);
        assert_eq!(
            paths[0].file_name().and_then(|s| s.to_str()),
            Some("model.safetensors")
        );
    }
}
