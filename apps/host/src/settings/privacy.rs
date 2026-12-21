//! One DWORD keeps the UI and the capture worker on a coherent set of rules.
//! Only the switches are persisted, never OCR text or matched values.
use crate::preferences;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrivacyRules {
    pub phone: bool,
    pub id_card: bool,
    pub api_key: bool,
    pub email: bool,
    pub bank_card: bool,
    pub ipv4: bool,
}

impl Default for PrivacyRules {
    fn default() -> Self {
        Self {
            phone: true,
            id_card: true,
            api_key: true,
            email: true,
            bank_card: false,
            ipv4: false,
        }
    }
}

impl PrivacyRules {
    pub(super) const KEY: &str = "CapturePrivacyV1";

    pub(super) fn decode(value: u32) -> Option<Self> {
        (value <= 0x3f).then_some(Self {
            phone: value & 1 != 0,
            id_card: value & 2 != 0,
            api_key: value & 4 != 0,
            email: value & 8 != 0,
            bank_card: value & 16 != 0,
            ipv4: value & 32 != 0,
        })
    }

    fn encode(self) -> u32 {
        u32::from(self.phone)
            | (u32::from(self.id_card) << 1)
            | (u32::from(self.api_key) << 2)
            | (u32::from(self.email) << 3)
            | (u32::from(self.bank_card) << 4)
            | (u32::from(self.ipv4) << 5)
    }

    pub fn load() -> Self {
        preferences::get(Self::KEY)
            .and_then(Self::decode)
            .unwrap_or_default()
    }

    pub fn save(self) -> bool {
        preferences::set(Self::KEY, self.encode())
    }

    pub fn any(self) -> bool {
        self.encode() != 0
    }
}

#[test]
fn privacy_switches_round_trip_including_all_disabled() {
    assert_eq!(PrivacyRules::default().encode(), 0x0f);
    for value in 0..=0x3f {
        let rules = PrivacyRules::decode(value).unwrap();
        assert_eq!(rules.encode(), value);
        assert_eq!(rules.any(), value != 0);
    }
    assert!(PrivacyRules::decode(0x40).is_none());
}
