use std::collections::HashMap;

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub enum PriorityFeeLevel {
    Low,
    Medium,
    High,
}

impl<'s> From<&'s std::ffi::OsStr> for PriorityFeeLevel {
    fn from(s: &'s std::ffi::OsStr) -> Self {
        match s.to_str() {
            Some("low") => PriorityFeeLevel::Low,
            Some("medium") => PriorityFeeLevel::Medium,
            Some("high") => PriorityFeeLevel::High,
            _ => panic!("Invalid priority fee level"),
        }
    }
}

#[derive(Clone, Serialize)]
pub struct PriorityFee {
    pub max: u64,
    pub ratio: f64,
    pub level: PriorityFeeLevel,
}

pub async fn get_latest_priority_fee() -> Result<[u64; 3], Box<dyn std::error::Error>> {
    let resp = reqwest::get("https://quicknode.com/_gas-tracker?slug=solana")
        .await?
        .json::<HashMap<String, serde_json::Value>>()
        .await?;

    let percentiles = resp
        .get("sol")
        .ok_or("Value `sol` not found")?
        .get("per_compute_unit")
        .ok_or("Value `per_compute_unit` not found")?
        .get("percentiles")
        .ok_or("Value `percentiles` not found")?;

    let low_priority_fee = percentiles
        .get("25")
        .ok_or("Value `25` not found")?
        .as_u64()
        .ok_or("Value `25` can not convert to u64")?;

    let medium_priority_fee = percentiles
        .get("50")
        .ok_or("Value `50` not found")?
        .as_u64()
        .ok_or("Value `50` can not convert to u64")?;

    let high_priority_fee = percentiles
        .get("75")
        .ok_or("Value `75` not found")?
        .as_u64()
        .ok_or("Value `75` can not convert to u64")?;

    Ok([low_priority_fee, medium_priority_fee, high_priority_fee])
}

pub async fn get_priority_fee(priority_fee: &PriorityFee) -> u64 {
    let latest_priority_fee = get_latest_priority_fee().await;

    let mut fee = match latest_priority_fee {
        Ok(latest_priority_fee) => match priority_fee.level {
            PriorityFeeLevel::Low => latest_priority_fee[0],
            PriorityFeeLevel::Medium => latest_priority_fee[1],
            PriorityFeeLevel::High => latest_priority_fee[2],
        },
        Err(_) => priority_fee.max,
    };
    fee = (fee as f64 * priority_fee.ratio).floor() as u64;
    if fee > priority_fee.max {
        fee = priority_fee.max;
    }
    tracing::info!("Priority fee: {}", fee);
    fee
}
