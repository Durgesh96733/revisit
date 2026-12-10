//! Per-business defaults read from the bundled profile JSON files (the same
//! files the UI uses), so loyalty and retention defaults have one source.

use crate::business::BusinessType;
use serde_json::Value;

pub fn json(bt: BusinessType) -> Value {
    let s = match bt {
        BusinessType::Cafe => include_str!("../../../profiles/cafe.json"),
        BusinessType::Salon => include_str!("../../../profiles/salon.json"),
        BusinessType::Gym => include_str!("../../../profiles/gym.json"),
        BusinessType::Boutique => include_str!("../../../profiles/boutique.json"),
        BusinessType::Clinic => include_str!("../../../profiles/clinic.json"),
    };
    serde_json::from_str(s).expect("profiles are validated in CI")
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_profiles_parse() {
        for b in super::BusinessType::ALL {
            assert_eq!(super::json(b)["id"], b.as_str());
        }
    }
}
