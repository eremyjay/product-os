use super::model::{Model, ModelDefinition};
use super::model_runner::ModelRunner;
use super::models::generic::Generic;
use super::models::llama::Llama;
use super::models::phi::Phi;
use super::models::qwen::Qwen;
use super::parameters::Parameters;
use candle_core::Error;
use serde::{Deserialize, Serialize};

/// Predefined model configurations for popular LLMs.
///
/// This enum provides ready-to-use configurations for well-known models,
/// making it easy to get started without manual configuration.
#[derive(Clone, Debug, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PredefinedModels {
    /// Qwen 2.5 Coder 7B model
    Qwen7BCoder,
    /// DeepSeek R1 distilled to Qwen 7B
    QwenDeepSeek,
    /// Microsoft Phi-3 mini model
    #[allow(non_camel_case_types)]
    Phi_3,
    /// Meta Llama 3.1 8B model
    #[allow(non_camel_case_types)]
    Llama_3_1,
    /// DeepSeek R1 distilled to Llama 8B
    #[allow(non_camel_case_types)]
    Llama_Deepseek,
    /// DeepSeek R1 full model
    #[allow(non_camel_case_types)]
    Deepseek_r1,
}

impl PredefinedModels {
    /// Returns a model instance and runner for this predefined configuration.
    pub fn get_model<'a>(
        &self,
        params: Option<Parameters>,
    ) -> Result<(Box<dyn Model>, ModelRunner<'a>), Error> {
        let definition = self.get_model_definition();
        let params = match params {
            Some(mut params) => {
                params.model_definition = definition;
                params
            }
            None => Parameters::new(definition),
        };

        match self {
            PredefinedModels::Qwen7BCoder | PredefinedModels::QwenDeepSeek => {
                let (model, runner) = Qwen::new(params)?;
                Ok((Box::new(model), runner))
            }
            PredefinedModels::Phi_3 => {
                let (model, runner) = Phi::new(params)?;
                Ok((Box::new(model), runner))
            }
            PredefinedModels::Llama_3_1 | PredefinedModels::Llama_Deepseek => {
                let (model, runner) = Llama::new(params)?;
                Ok((Box::new(model), runner))
            }
            _ => {
                let (model, runner) = Generic::new(params)?;
                Ok((Box::new(model), runner))
            }
        }
    }

    /// Returns the `ModelDefinition` for this predefined model.
    pub fn get_model_definition(&self) -> ModelDefinition {
        match self {
            PredefinedModels::Qwen7BCoder => ModelDefinition {
                name: "qwen-7b-coder".to_string(),
                base_repo: Some("Qwen/Qwen2.5-7B-Instruct".to_string()),
                model_repo: "lmstudio-community/Qwen2.5-Coder-7B-Instruct-GGUF".to_string(),
                revision: None,
                gg_filename: "Qwen2.5-Coder-7B-Instruct-Q6_K.gguf".to_string(),
                kind: "qwen".to_string(),
                external_model_name: "qwen2.5-coder:7br".to_string(),
            },
            PredefinedModels::QwenDeepSeek => ModelDefinition {
                name: "deepseek-r1-qwen-7b".to_string(),
                base_repo: Some("deepseek-ai/DeepSeek-R1-Distill-Qwen-7B".to_string()),
                model_repo: "mradermacher/DeepSeek-R1-ComputerScience-COT-Qwen-7B-FineTuned-GGUF"
                    .to_string(),
                revision: None,
                gg_filename: "DeepSeek-R1-ComputerScience-COT-Qwen-7B-FineTuned.Q6_K.gguf"
                    .to_string(),
                kind: "deepseek".to_string(),
                external_model_name: "qwen2.5-3b-think-r1".to_string(),
            },
            PredefinedModels::Phi_3 => ModelDefinition {
                name: "phi-3".to_string(),
                base_repo: Some("microsoft/Phi-3-mini-4k-instruct".to_string()),
                model_repo: "microsoft/Phi-3-mini-4k-instruct-gguf".to_string(),
                revision: None,
                gg_filename: "Phi-3-mini-4k-instruct-q4.gguf".to_string(),
                kind: "phi3".to_string(),
                external_model_name: "phi3".to_string(),
            },
            PredefinedModels::Llama_3_1 => ModelDefinition {
                name: "llama-3.1".to_string(),
                base_repo: Some("unsloth/Meta-Llama-3.1-8B".to_string()),
                model_repo: "QuantFactory/Replete-Coder-V2-Llama-3.1-8b-GGUF".to_string(),
                revision: None,
                gg_filename: "Replete-Coder-V2-Llama-3.1-8b.Q5_0.gguf".to_string(),
                kind: "8b".to_string(),
                external_model_name: "llama3.1:8b".to_string(),
            },
            PredefinedModels::Llama_Deepseek => ModelDefinition {
                name: "llama-deepseek".to_string(),
                base_repo: Some("deepseek-ai/DeepSeek-R1-Distill-Llama-8B".to_string()),
                model_repo: "unsloth/DeepSeek-R1-Distill-Llama-8B-GGUF".to_string(),
                revision: None,
                gg_filename: "DeepSeek-R1-Distill-Llama-8B-Q4_K_M.gguf".to_string(),
                kind: "r1".to_string(),
                external_model_name: "MHKetbi/DeepSeek-R1-Distill-Llama-8B-NexaQuant".to_string(),
            },
            PredefinedModels::Deepseek_r1 => ModelDefinition {
                name: "deepseek-r1".to_string(),
                base_repo: Some("".to_string()),
                model_repo: "".to_string(),
                revision: None,
                gg_filename: "".to_string(),
                kind: "r1".to_string(),
                external_model_name: "deepseek-r1".to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_qwen7b_coder_definition() {
        let def = PredefinedModels::Qwen7BCoder.get_model_definition();

        assert_eq!(def.name, "qwen-7b-coder");
        assert_eq!(def.base_repo, Some("Qwen/Qwen2.5-7B-Instruct".to_string()));
        assert_eq!(
            def.model_repo,
            "lmstudio-community/Qwen2.5-Coder-7B-Instruct-GGUF"
        );
        assert_eq!(def.revision, None);
        assert_eq!(def.gg_filename, "Qwen2.5-Coder-7B-Instruct-Q6_K.gguf");
        assert_eq!(def.kind, "qwen");
        assert_eq!(def.external_model_name, "qwen2.5-coder:7br");
    }

    #[test]
    fn test_qwen_deepseek_definition() {
        let def = PredefinedModels::QwenDeepSeek.get_model_definition();

        assert_eq!(def.name, "deepseek-r1-qwen-7b");
        assert_eq!(
            def.base_repo,
            Some("deepseek-ai/DeepSeek-R1-Distill-Qwen-7B".to_string())
        );
        assert_eq!(
            def.model_repo,
            "mradermacher/DeepSeek-R1-ComputerScience-COT-Qwen-7B-FineTuned-GGUF"
        );
        assert_eq!(def.revision, None);
        assert_eq!(
            def.gg_filename,
            "DeepSeek-R1-ComputerScience-COT-Qwen-7B-FineTuned.Q6_K.gguf"
        );
        assert_eq!(def.kind, "deepseek");
        assert_eq!(def.external_model_name, "qwen2.5-3b-think-r1");
    }

    #[test]
    fn test_phi3_definition() {
        let def = PredefinedModels::Phi_3.get_model_definition();

        assert_eq!(def.name, "phi-3");
        assert_eq!(
            def.base_repo,
            Some("microsoft/Phi-3-mini-4k-instruct".to_string())
        );
        assert_eq!(def.model_repo, "microsoft/Phi-3-mini-4k-instruct-gguf");
        assert_eq!(def.revision, None);
        assert_eq!(def.gg_filename, "Phi-3-mini-4k-instruct-q4.gguf");
        assert_eq!(def.kind, "phi3");
        assert_eq!(def.external_model_name, "phi3");
    }

    #[test]
    fn test_llama_3_1_definition() {
        let def = PredefinedModels::Llama_3_1.get_model_definition();

        assert_eq!(def.name, "llama-3.1");
        assert_eq!(def.base_repo, Some("unsloth/Meta-Llama-3.1-8B".to_string()));
        assert_eq!(
            def.model_repo,
            "QuantFactory/Replete-Coder-V2-Llama-3.1-8b-GGUF"
        );
        assert_eq!(def.revision, None);
        assert_eq!(def.gg_filename, "Replete-Coder-V2-Llama-3.1-8b.Q5_0.gguf");
        assert_eq!(def.kind, "8b");
        assert_eq!(def.external_model_name, "llama3.1:8b");
    }

    #[test]
    fn test_llama_deepseek_definition() {
        let def = PredefinedModels::Llama_Deepseek.get_model_definition();

        assert_eq!(def.name, "llama-deepseek");
        assert_eq!(
            def.base_repo,
            Some("deepseek-ai/DeepSeek-R1-Distill-Llama-8B".to_string())
        );
        assert_eq!(def.model_repo, "unsloth/DeepSeek-R1-Distill-Llama-8B-GGUF");
        assert_eq!(def.revision, None);
        assert_eq!(def.gg_filename, "DeepSeek-R1-Distill-Llama-8B-Q4_K_M.gguf");
        assert_eq!(def.kind, "r1");
        assert_eq!(
            def.external_model_name,
            "MHKetbi/DeepSeek-R1-Distill-Llama-8B-NexaQuant"
        );
    }

    #[test]
    fn test_deepseek_r1_definition() {
        let def = PredefinedModels::Deepseek_r1.get_model_definition();

        assert_eq!(def.name, "deepseek-r1");
        assert_eq!(def.base_repo, Some("".to_string()));
        assert_eq!(def.model_repo, "");
        assert_eq!(def.revision, None);
        assert_eq!(def.gg_filename, "");
        assert_eq!(def.kind, "r1");
        assert_eq!(def.external_model_name, "deepseek-r1");
    }

    #[test]
    fn test_all_predefined_models_have_names() {
        let models = vec![
            PredefinedModels::Qwen7BCoder,
            PredefinedModels::QwenDeepSeek,
            PredefinedModels::Phi_3,
            PredefinedModels::Llama_3_1,
            PredefinedModels::Llama_Deepseek,
            PredefinedModels::Deepseek_r1,
        ];

        for model in models {
            let def = model.get_model_definition();
            assert!(!def.name.is_empty(), "Model name should not be empty");
            assert!(!def.kind.is_empty(), "Model kind should not be empty");
            assert!(
                !def.external_model_name.is_empty(),
                "External model name should not be empty"
            );
        }
    }

    #[test]
    fn test_predefined_models_enum_equality() {
        assert_eq!(PredefinedModels::Qwen7BCoder, PredefinedModels::Qwen7BCoder);
        assert_ne!(PredefinedModels::Qwen7BCoder, PredefinedModels::Phi_3);
        assert_ne!(
            PredefinedModels::Llama_3_1,
            PredefinedModels::Llama_Deepseek
        );
    }

    #[test]
    fn test_predefined_models_serialization() {
        let models = vec![
            PredefinedModels::Qwen7BCoder,
            PredefinedModels::QwenDeepSeek,
            PredefinedModels::Phi_3,
            PredefinedModels::Llama_3_1,
            PredefinedModels::Llama_Deepseek,
            PredefinedModels::Deepseek_r1,
        ];

        for model in models {
            let json = serde_json::to_string(&model).unwrap();
            let deserialized: PredefinedModels = serde_json::from_str(&json).unwrap();
            assert_eq!(model, deserialized);
        }
    }

    #[test]
    fn test_model_definition_methods() {
        let def = PredefinedModels::Qwen7BCoder.get_model_definition();

        assert_eq!(def.name(), "qwen-7b-coder");
        assert_eq!(def.tokenizer_hf_repo_name(), "Qwen/Qwen2.5-7B-Instruct");
        assert_eq!(
            def.model_hf_repo_name(),
            "lmstudio-community/Qwen2.5-Coder-7B-Instruct-GGUF"
        );
        assert_eq!(def.model_hf_revision(), "main");
        assert_eq!(def.model_gg_name(), "Qwen2.5-Coder-7B-Instruct-Q6_K.gguf");
    }

    #[test]
    fn test_phi3_has_base_repo() {
        let def = PredefinedModels::Phi_3.get_model_definition();
        assert!(def.base_repo.is_some());
        assert_eq!(
            def.tokenizer_hf_repo_name(),
            "microsoft/Phi-3-mini-4k-instruct"
        );
    }
}
