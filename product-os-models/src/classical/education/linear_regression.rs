//! Education content for Linear Regression.

use crate::core::traits::*;

/// Returns education content for Linear Regression (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Linear Regression".into(),
        summary: "Predicts a continuous target variable as a linear combination of input features.".into(),
        theory: r#"
## Linear Regression

Linear regression models the relationship between a dependent variable $y$ and
one or more independent variables $\mathbf{x}$ using a linear equation:

$$\hat{y} = \mathbf{w}^T \mathbf{x} + b$$

where $\mathbf{w}$ is the weight vector and $b$ is the bias (intercept).

### Ordinary Least Squares (OLS)

The weights are found by minimizing the sum of squared residuals:

$$\min_{\mathbf{w}, b} \sum_{i=1}^{n} (y_i - \hat{y}_i)^2$$

The closed-form solution is given by the **normal equations**:

$$\mathbf{w} = (\mathbf{X}^T \mathbf{X})^{-1} \mathbf{X}^T \mathbf{y}$$

### Assumptions

1. **Linearity**: The relationship between features and target is linear.
2. **Independence**: Observations are independent of each other.
3. **Homoscedasticity**: Constant variance of errors.
4. **Normality**: Errors are normally distributed (for inference).
5. **No multicollinearity**: Features are not perfectly correlated.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Data Preparation".into(), description: "Arrange features as matrix X, targets as vector y. Optionally standardize features.".into(), visualization_hint: Some("scatter_plot".into()) },
            EducationStep { title: "Fit".into(), description: "Compute weights using normal equations w = (X^T X)^{-1} X^T y, or use gradient descent for large datasets.".into(), visualization_hint: Some("line_fit".into()) },
            EducationStep { title: "Predict".into(), description: "For new data, compute y_hat = Xw + b.".into(), visualization_hint: None },
            EducationStep { title: "Evaluate".into(), description: "Compute R-squared, MSE, MAE on held-out test data.".into(), visualization_hint: Some("residual_plot".into()) },
        ],
        use_cases: vec![
            "Predicting house prices from features (size, bedrooms, location)".into(),
            "Estimating sales from advertising spend".into(),
            "Baseline model for regression tasks".into(),
            "Understanding feature importance via coefficients".into(),
        ],
        limitations: vec![
            "Assumes linear relationship between features and target".into(),
            "Sensitive to outliers".into(),
            "Assumes no multicollinearity among features".into(),
            "Not suitable for classification tasks".into(),
            "Cannot capture non-linear patterns without feature engineering".into(),
        ],
        key_formulas: vec![
            Formula { name: "Prediction".into(), latex: r"\hat{y} = \mathbf{w}^T \mathbf{x} + b".into(), description: "Linear combination of weights and features".into() },
            Formula { name: "MSE Loss".into(), latex: r"\text{MSE} = \frac{1}{n}\sum_{i=1}^{n}(y_i - \hat{y}_i)^2".into(), description: "Mean squared error objective".into() },
            Formula { name: "Normal Equations".into(), latex: r"\mathbf{w} = (\mathbf{X}^T\mathbf{X})^{-1}\mathbf{X}^T\mathbf{y}".into(), description: "Closed-form solution for OLS".into() },
            Formula { name: "R-squared".into(), latex: r"R^2 = 1 - \frac{SS_{res}}{SS_{tot}}".into(), description: "Coefficient of determination (proportion of variance explained)".into() },
        ],
        references: vec![
            Reference { title: "Introduction to Statistical Learning (Ch. 3)".into(), url: Some("https://www.statlearning.com/".into()), authors: Some("James, Witten, Hastie, Tibshirani".into()) },
            Reference { title: "The Elements of Statistical Learning (Ch. 3)".into(), url: Some("https://hastie.su.domains/ElemStatLearn/".into()), authors: Some("Hastie, Tibshirani, Friedman".into()) },
        ],
        training_tips: vec![
            "Standardize features before training to ensure coefficients are comparable and gradient descent converges faster".into(),
            "Check for multicollinearity using VIF; drop or combine highly correlated features".into(),
            "Examine residual plots after training to verify the homoscedasticity assumption holds".into(),
            "Start with linear regression as a baseline before trying more complex models".into(),
            "If R-squared is low, consider adding polynomial or interaction features".into(),
        ],
    }
}
