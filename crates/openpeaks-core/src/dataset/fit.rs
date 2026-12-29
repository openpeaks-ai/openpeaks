//! Least-squares fits used by `Step::Fit`.

use super::{FitParam, config_error};
use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FitResult {
    pub(crate) params: Vec<FitParam>,
    pub(crate) r_squared: f64,
    /// Intercept of the internal regression (CP in W for critical power).
    pub(crate) raw_a: f64,
    /// Slope of the internal regression (W' in J for critical power).
    pub(crate) raw_b: f64,
}

fn validate_points(points: &[(f64, f64)], label: &str) -> Result<(), CoreError> {
    if points.len() < 3 {
        return Err(config_error(format!(
            "{label} fit needs at least 3 points, got {}",
            points.len()
        )));
    }
    let mut xs = Vec::with_capacity(points.len());
    for (index, (x, y)) in points.iter().enumerate() {
        if !x.is_finite() || !y.is_finite() {
            return Err(config_error(format!(
                "{label} fit point {index} has a non-finite value ({x}, {y})"
            )));
        }
        if *x <= 0.0 || *y <= 0.0 {
            return Err(config_error(format!(
                "{label} fit point {index} must have positive x and y, got ({x}, {y})"
            )));
        }
        xs.push(*x);
    }
    xs.sort_by(f64::total_cmp);
    let mut distinct = 1;
    for pair in xs.windows(2) {
        if pair[1] != pair[0] {
            distinct += 1;
        }
    }
    if distinct < 3 {
        return Err(config_error(format!(
            "{label} fit needs at least 3 distinct x values, got {distinct}"
        )));
    }
    Ok(())
}

/// Ordinary least squares of `y` on `x`: returns `(intercept, slope)`.
fn regress(xs: &[f64], ys: &[f64]) -> (f64, f64) {
    let count = xs.len() as f64;
    let mean_x = xs.iter().sum::<f64>() / count;
    let mean_y = ys.iter().sum::<f64>() / count;
    let mut sxx = 0.0;
    let mut sxy = 0.0;
    for (x, y) in xs.iter().zip(ys) {
        let dx = x - mean_x;
        sxx += dx * dx;
        sxy += dx * (y - mean_y);
    }
    let slope = sxy / sxx;
    let intercept = mean_y - slope * mean_x;
    (intercept, slope)
}

fn coefficient_of_determination(
    ys: &[f64],
    predictions: &[f64],
    label: &str,
) -> Result<f64, CoreError> {
    let mean_y = ys.iter().sum::<f64>() / ys.len() as f64;
    let ss_tot: f64 = ys.iter().map(|y| (y - mean_y).powi(2)).sum();
    if ss_tot <= 0.0 {
        return Err(config_error(format!(
            "{label} fit cannot compute R²: all y values are identical (flat data)"
        )));
    }
    let ss_res: f64 = ys
        .iter()
        .zip(predictions)
        .map(|(y, prediction)| (y - prediction).powi(2))
        .sum();
    Ok((1.0 - ss_res / ss_tot).min(1.0))
}

/// Fits `y = intercept + slope * x`.
pub(crate) fn fit_linear(points: &[(f64, f64)]) -> Result<FitResult, CoreError> {
    validate_points(points, "linear")?;
    let xs: Vec<f64> = points.iter().map(|(x, _)| *x).collect();
    let ys: Vec<f64> = points.iter().map(|(_, y)| *y).collect();
    let (intercept, slope) = regress(&xs, &ys);
    if !intercept.is_finite() || !slope.is_finite() {
        return Err(config_error(
            "linear fit produced a non-finite slope or intercept",
        ));
    }
    let predictions: Vec<f64> = xs.iter().map(|x| intercept + slope * x).collect();
    let r_squared = coefficient_of_determination(&ys, &predictions, "linear")?;
    Ok(FitResult {
        params: vec![
            FitParam {
                name: "intercept".to_string(),
                value: intercept,
                unit: None,
            },
            FitParam {
                name: "slope".to_string(),
                value: slope,
                unit: None,
            },
        ],
        r_squared,
        raw_a: intercept,
        raw_b: slope,
    })
}

/// Fits `P(t) = CP + W' / t` by regressing `P` on `1/t`.
pub(crate) fn fit_critical_power(points: &[(f64, f64)]) -> Result<FitResult, CoreError> {
    validate_points(points, "critical power")?;
    let xs: Vec<f64> = points.iter().map(|(seconds, _)| *seconds).collect();
    let ys: Vec<f64> = points.iter().map(|(_, power)| *power).collect();
    let inverse: Vec<f64> = xs.iter().map(|x| 1.0 / x).collect();
    let (cp, w_prime) = regress(&inverse, &ys);
    if !cp.is_finite() || !w_prime.is_finite() {
        return Err(config_error(
            "critical power fit produced a non-finite CP or W'",
        ));
    }
    let predictions: Vec<f64> = xs.iter().map(|seconds| cp + w_prime / seconds).collect();
    let r_squared = coefficient_of_determination(&ys, &predictions, "critical power")?;
    if cp <= 0.0 {
        return Err(config_error(format!(
            "critical power fit produced a non-positive CP ({cp:.3} W); the power-duration data is not aerobic"
        )));
    }
    if w_prime <= 0.0 {
        return Err(config_error(format!(
            "critical power fit produced a non-positive W' ({w_prime:.1} J); the power-duration data must fall with duration"
        )));
    }
    Ok(FitResult {
        params: vec![
            FitParam {
                name: "cp".to_string(),
                value: cp,
                unit: Some("W".to_string()),
            },
            FitParam {
                name: "w_prime".to_string(),
                value: w_prime / 1000.0,
                unit: Some("kJ".to_string()),
            },
        ],
        r_squared,
        raw_a: cp,
        raw_b: w_prime,
    })
}
