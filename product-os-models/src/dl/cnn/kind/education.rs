//! Educatable implementation for CNN model kind.

use super::super::education::cnn_education;
use super::CnnKind;
use crate::core::traits::Educatable;

impl Educatable for CnnKind {
    fn education_content(&self) -> crate::core::traits::EducationContent {
        cnn_education(&self.variant)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::traits::Educatable;

    #[test]
    fn test_cnn_kind_education() {
        let kind = CnnKind::simple();
        let edu = kind.education_content();
        assert!(edu.title.contains("CNN"));
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.key_formulas.is_empty());
    }
}
