//! Educatable implementation for RNN model kinds.

use super::RnnKind;
use crate::core::traits::Educatable;
use crate::dl::rnn::education::rnn_education;

impl Educatable for RnnKind {
    fn education_content(&self) -> crate::core::traits::EducationContent {
        rnn_education(self.variant())
    }
}
