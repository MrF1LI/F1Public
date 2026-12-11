//! CVSS v3.1 base equation and rounding from FIRST's specification, sections 7 and Appendix A.
use anyhow::{Result, ensure};
pub fn base(vector: &str) -> Result<f64> {
    let parts = vector
        .strip_prefix("CVSS:3.1/")
        .ok_or_else(|| anyhow::anyhow!("Use a CVSS:3.1 base vector"))?;
    let mut metrics = std::collections::BTreeMap::new();
    for part in parts.split('/') {
        let (k, v) = part
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("Invalid CVSS metric"))?;
        ensure!(metrics.insert(k, v).is_none(), "Duplicate CVSS metric");
    }
    ensure!(
        metrics.len() == 8,
        "Supply all eight base metrics without temporal/environmental metrics"
    );
    let value = |name, choices: &[(&str, f64)]| -> Result<f64> {
        choices
            .iter()
            .find(|(s, _)| Some(s) == metrics.get(name))
            .map(|(_, v)| *v)
            .ok_or_else(|| anyhow::anyhow!("Invalid CVSS {name}"))
    };
    let changed = match metrics.get("S") {
        Some(&"U") => false,
        Some(&"C") => true,
        _ => anyhow::bail!("Invalid CVSS scope"),
    };
    let av = value("AV", &[("N", 0.85), ("A", 0.62), ("L", 0.55), ("P", 0.2)])?;
    let ac = value("AC", &[("L", 0.77), ("H", 0.44)])?;
    let pr = value(
        "PR",
        &[
            ("N", 0.85),
            ("L", if changed { 0.68 } else { 0.62 }),
            ("H", if changed { 0.5 } else { 0.27 }),
        ],
    )?;
    let ui = value("UI", &[("N", 0.85), ("R", 0.62)])?;
    let impacts = [("N", 0.), ("L", 0.22), ("H", 0.56)];
    let iss = 1.
        - (1. - value("C", &impacts)?)
            * (1. - value("I", &impacts)?)
            * (1. - value("A", &impacts)?);
    let impact = if changed {
        7.52 * (iss - 0.029) - 3.25 * (iss - 0.02).powi(15)
    } else {
        6.42 * iss
    };
    if impact <= 0. {
        return Ok(0.);
    }
    let sum = (impact + 8.22 * av * ac * pr * ui) * if changed { 1.08 } else { 1. };
    let integer = (sum.min(10.) * 100_000.).round() as u64;
    Ok(if integer.is_multiple_of(10_000) {
        integer as f64 / 100_000.
    } else {
        (integer / 10_000 + 1) as f64 / 10.
    })
}
