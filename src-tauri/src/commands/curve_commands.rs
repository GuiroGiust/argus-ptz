use crate::models::{BezierParams, CurveType};

#[tauri::command]
pub fn evaluate_curve(input: f64, curve: CurveType, bezier: BezierParams) -> f64 {
    crate::services::curve_engine::apply_curve(input, curve, bezier)
}
