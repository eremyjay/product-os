//! Categorical encoding transforms.
//!
//! These transforms convert categorical (string) columns into numeric
//! representations suitable for machine learning algorithms.

pub mod label_encoder;
pub mod one_hot;
pub mod ordinal_encoder;
pub mod target_encoder;

pub use label_encoder::LabelEncoder;
pub use one_hot::OneHotEncoder;
pub use ordinal_encoder::OrdinalEncoder;
pub use target_encoder::TargetEncoder;
