//! Educatable implementation for Transformer models.

use crate::core::traits::Educatable;

use crate::dl::transformer::education::transformer_education;

use super::TransformerKind;

impl Educatable for TransformerKind {
    fn education_content(&self) -> crate::core::traits::EducationContent {
        transformer_education(&self.variant)
    }
}
