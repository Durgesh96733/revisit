use serde::{Deserialize, Serialize};

/// The business type an installer is built for. Fixed at build time and
/// recorded in the encrypted settings on first run; a mismatch refuses to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BusinessType {
    Cafe,
    Salon,
    Gym,
    Boutique,
    Clinic,
}

impl BusinessType {
    pub const ALL: [BusinessType; 5] = [
        BusinessType::Cafe,
        BusinessType::Salon,
        BusinessType::Gym,
        BusinessType::Boutique,
        BusinessType::Clinic,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            BusinessType::Cafe => "cafe",
            BusinessType::Salon => "salon",
            BusinessType::Gym => "gym",
            BusinessType::Boutique => "boutique",
            BusinessType::Clinic => "clinic",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.as_str() == s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        for b in BusinessType::ALL {
            assert_eq!(BusinessType::parse(b.as_str()), Some(b));
        }
        assert_eq!(BusinessType::parse("Cafe"), None);
        assert_eq!(BusinessType::parse(""), None);
    }
}
