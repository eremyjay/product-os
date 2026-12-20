//! Education content for ARIMA.

use crate::core::traits::*;

/// Returns education content for ARIMA (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "ARIMA".into(),
        summary: "Autoregressive Integrated Moving Average for univariate time-series forecasting.".into(),
        theory: r#"
## ARIMA

ARIMA (AutoRegressive Integrated Moving Average) models univariate time series by combining:

- **AR(p)**: Autoregressive — $y_t$ depends on past $p$ values
- **I(d)**: Integrated — differencing $d$ times to achieve stationarity
- **MA(q)**: Moving Average — $y_t$ depends on past $q$ forecast errors

### ARIMA(p,d,q)

$$\tilde{y}_t = c + \phi_1 \tilde{y}_{t-1} + \cdots + \phi_p \tilde{y}_{t-p} + \theta_1 \varepsilon_{t-1} + \cdots + \theta_q \varepsilon_{t-q}$$

where $\tilde{y}_t$ is the differenced series and $\varepsilon_t$ are residuals.

### Differencing

$$y'_t = y_t - y_{t-1}$$

Repeated $d$ times to remove trend and achieve stationarity.

### Yule-Walker / OLS

AR coefficients are estimated via normal equations; MA via iterative residual fitting.
"#.into(),
        how_it_works: vec![
            EducationStep {
                title: "Differencing".into(),
                description: "Apply d differences to achieve stationarity.".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Fit AR".into(),
                description: "Estimate AR coefficients via Yule-Walker or OLS.".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Fit MA".into(),
                description: "Estimate MA coefficients from residuals.".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Forecast".into(),
                description: "Use AR and MA terms to predict future values.".into(),
                visualization_hint: Some("forecast_plot".into()),
            },
        ],
        use_cases: vec![
            "Sales forecasting".into(),
            "Stock price prediction".into(),
            "Demand planning".into(),
        ],
        limitations: vec![
            "Univariate only".into(),
            "Assumes stationarity after differencing".into(),
            "Linear model".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "AR(p)".into(),
                latex: r"y_t = c + \phi_1 y_{t-1} + \cdots + \phi_p y_{t-p}".into(),
                description: "Autoregressive component".into(),
            },
            Formula {
                name: "MA(q)".into(),
                latex: r"y_t = \mu + \varepsilon_t + \theta_1 \varepsilon_{t-1} + \cdots".into(),
                description: "Moving average component".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Time Series Analysis: Forecasting and Control".into(),
                url: None,
                authors: Some("Box, Jenkins, Reinsel".into()),
            },
        ],
        training_tips: vec![
            "Use first column of input as univariate series".into(),
            "Check stationarity; increase d if needed".into(),
        ],
    }
}
