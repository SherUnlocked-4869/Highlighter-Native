//! 品牌适配层。未知能力保留为空，不能从设备类型推断写入协议。
pub mod airpods;
pub mod ajazz_ak980;
pub mod akg;
pub mod apple_trackpad;
pub mod atk_holtek;
pub mod atk_nano;
pub mod aula;
pub mod aula_f108;
pub mod aula_f99;
pub mod aula_g9;
pub mod aula_hfd;
pub mod aula_hfd_mechanical;
pub mod aula_l9;
pub mod aula_sc580;
pub mod aula_sc580se;
pub mod aula_v9pro;
pub mod barracuda_x;
pub mod bluetooth;
mod channel;
pub mod cherry;
pub mod compx;
pub mod corsair_mouse;
pub mod dareu;
pub mod dareu_em901;
pub mod delux;
mod descriptor;
pub mod edifier;
pub mod eightbitdo;
pub mod endgame_we;
mod enumeration;
pub mod eweadn;
pub mod eweadn_s9pro;
pub mod eweadn_x23;
pub mod eweadn_x87;
mod feature;
pub mod fifine_ht6;
pub mod flydigi;
pub mod g3m;
pub mod gamesir;
pub mod gearhub;
pub mod headset;
pub mod hecate_g5m;
pub mod hecate_wireless;
pub mod hyperx;
pub mod inphic;
pub mod inphic_in9;
pub mod inphic_receiver;
pub mod inzone;
pub mod issue_devices;
pub mod keyboard20;
pub mod langtu;
pub mod lingbao;
pub mod lofree;
pub mod logitech;
pub mod logitech_headset;
pub mod mchose_a5;
pub mod mchose_g3;
pub mod mchose_glw;
pub mod mchose_k87s;
pub mod mchose_k99;
pub mod mchose_mc;
pub mod mchose_modern;
pub mod mchose_mouse;
pub mod mchose_qhw;
pub mod mchose_r9;
pub mod mchose_readonly;
pub mod mojhon;
pub mod moondrop;
pub mod ndiy_n1;
pub mod nuphy;
pub mod page_command;
pub mod pulsar;
pub mod rainy75v2;
pub mod rapoo;
mod rapoo_config;
pub mod rapoo_legacy;
pub mod rapoo_mt560;
pub mod rapoo_office;
pub mod rapoo_vt3pro;
pub mod razer;
mod razer_capabilities;
pub mod razer_kraken;
pub mod readonly_table;
mod rfcomm;
pub mod rog;
pub mod rog_keyboard;
pub mod sony;
pub mod sony_mdr;
pub mod soundcore;
pub mod standard;
pub mod status;
pub mod steelseries;
pub mod steelseries_mouse;
pub mod thunderobot;
pub mod trace;
pub mod valkyrie_m3;
pub mod veekos;
pub mod vgn;
pub mod vgn_beiying;
pub mod vgn_dragonfly3;
pub mod vgn_keyboard;
pub mod vgn_ry;
pub mod via_keyboard;
pub mod weikav_max102;
pub mod wireless_keyboards;
pub mod xiberia;
pub mod zowie;

pub use crate::device::{Battery, BatteryLevel, Dpi};
use crate::{device::DeviceFamily, hid::HidInterface, win32::HidApi};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BackendId {
    AppleTrackpad,
    BarracudaX,
    Rog,
    RogKeyboard,
    Logitech,
    LogitechHeadset,
    Rapoo,
    RapooLegacy,
    RapooOffice,
    RapooMt560,
    RapooVt3Pro,
    Vgn,
    VgnBeiying,
    VgnDragonfly3,
    VgnRy,
    VgnKeyboard,
    CompX,
    Razer,
    PageCommand,
    Headset,
    Keyboard20,
    MchoseQhw,
    MchoseMouse,
    MchoseModern,
    MchoseG3,
    MchoseReadonly,
    Nuphy,
    WeikavMax102,
    Rainy75V2,
    EndgameWe,
    MchoseGlw,
    MchoseK99,
    MchoseK87s,
    MchoseMc,
    MchoseR9,
    Moondrop,
    Edifier,
    EweadnS9,
    EweadnS9Pro,
    EweadnX23,
    EweadnX87,
    Dareu,
    DareuEm901,
    EightBitDo,
    Flydigi,
    GameSir,
    GearHub,
    G3m,
    AjazzAk980,
    VeekosShine60,
    Aula,
    AulaSc580,
    AulaHfd,
    AulaHfdMechanical,
    AulaV9Pro,
    AulaF99,
    AulaF108,
    AtkNano,
    AtkHoltek,
    Lingbao,
    Cherry,
    Lofree,
    Nova,
    Inzone,
    HyperX,
    DualSense,
    XInput,
    Bluetooth,
    Xiberia,
    FifineHt6,
    StandardHid,
    Thunderobot,
    Akg,
    LangtuT98,
    Pulsar,
    Inphic,
    InphicIn9,
    InphicReceiver,
    Mojhon,
    Delux,
    HecateWireless,
    HecateG5m,
    AulaG9,
    AulaL9,
    MchoseA5,
    RazerKraken,
    ViaKeyboard,
    ReadonlyTable,
    SteelSeriesMouse,
    CorsairMouse,
    Zowie,
    Evo80,
    SemicoKeyboard,
    ValkyrieM3,
    AulaSc580Se,
    AtkHfd,
    RogSpeedNova,
    HjsS1V2,
    NdiyN1,
}

pub const ADDITIONAL_BACKENDS: [BackendId; 98] = [
    BackendId::AtkHfd,
    BackendId::RogSpeedNova,
    BackendId::HjsS1V2,
    BackendId::NdiyN1,
    BackendId::AppleTrackpad,
    BackendId::BarracudaX,
    BackendId::Evo80,
    BackendId::SemicoKeyboard,
    BackendId::WeikavMax102,
    BackendId::AulaSc580,
    BackendId::AulaSc580Se,
    BackendId::Nuphy,
    BackendId::Rainy75V2,
    BackendId::EndgameWe,
    BackendId::MchoseG3,
    BackendId::MchoseReadonly,
    BackendId::RogKeyboard,
    BackendId::RapooVt3Pro,
    BackendId::InphicReceiver,
    BackendId::Logitech,
    BackendId::LogitechHeadset,
    BackendId::Rapoo,
    BackendId::Vgn,
    BackendId::VgnBeiying,
    BackendId::VgnDragonfly3,
    BackendId::VgnKeyboard,
    BackendId::CompX,
    BackendId::Razer,
    BackendId::PageCommand,
    BackendId::Headset,
    BackendId::Keyboard20,
    BackendId::MchoseQhw,
    BackendId::MchoseMouse,
    BackendId::MchoseGlw,
    BackendId::Edifier,
    BackendId::EweadnS9,
    BackendId::EweadnS9Pro,
    BackendId::Dareu,
    BackendId::GearHub,
    BackendId::G3m,
    BackendId::Cherry,
    BackendId::Lofree,
    BackendId::Nova,
    BackendId::EightBitDo,
    BackendId::Flydigi,
    BackendId::GameSir,
    BackendId::Aula,
    BackendId::Inzone,
    BackendId::HyperX,
    BackendId::DualSense,
    BackendId::XInput,
    BackendId::Bluetooth,
    BackendId::VgnRy,
    BackendId::MchoseModern,
    BackendId::MchoseK99,
    BackendId::Moondrop,
    BackendId::RapooLegacy,
    BackendId::RapooOffice,
    BackendId::AulaHfd,
    BackendId::MchoseMc,
    BackendId::AulaF99,
    BackendId::AtkNano,
    BackendId::AjazzAk980,
    BackendId::VeekosShine60,
    BackendId::EweadnX23,
    BackendId::EweadnX87,
    BackendId::Xiberia,
    BackendId::AtkHoltek,
    BackendId::FifineHt6,
    BackendId::MchoseK87s,
    BackendId::Lingbao,
    BackendId::AulaF108,
    BackendId::RapooMt560,
    BackendId::MchoseR9,
    BackendId::AulaV9Pro,
    BackendId::DareuEm901,
    BackendId::AulaHfdMechanical,
    BackendId::Thunderobot,
    BackendId::Akg,
    BackendId::LangtuT98,
    BackendId::Pulsar,
    BackendId::Inphic,
    BackendId::InphicIn9,
    BackendId::Mojhon,
    BackendId::Delux,
    BackendId::HecateWireless,
    BackendId::HecateG5m,
    BackendId::AulaG9,
    BackendId::AulaL9,
    BackendId::MchoseA5,
    BackendId::RazerKraken,
    BackendId::ViaKeyboard,
    BackendId::SteelSeriesMouse,
    BackendId::CorsairMouse,
    BackendId::Zowie,
    BackendId::ValkyrieM3,
    BackendId::ReadonlyTable,
    BackendId::StandardHid,
];

impl BackendId {
    pub fn name(self) -> &'static str {
        match self {
            Self::AppleTrackpad => "Apple Magic Trackpad 2",
            Self::BarracudaX => "Razer Barracuda X",
            Self::Rog => "ROG",
            Self::AtkHfd => "ATK A87 Pro",
            Self::RogSpeedNova => "ROG SpeedNova 8K",
            Self::HjsS1V2 => "HJS S1-V2",
            Self::NdiyN1 => "NDIY-狂牙 N1",
            Self::RogKeyboard => "ROG OMNI keyboard",
            Self::RapooVt3Pro => "Rapoo VT3 PRO MAX",
            Self::InphicReceiver => "Inphic B5 receiver",
            Self::Logitech => "Logitech HID++",
            Self::LogitechHeadset => "Logitech G PRO X 2",
            Self::Rapoo => "Rapoo nRF54L",
            Self::RapooLegacy => "Rapoo VT legacy",
            Self::RapooOffice => "Rapoo office mouse",
            Self::RapooMt560 => "Rapoo MT560",
            Self::Vgn => "VGN V98 Pro V3",
            Self::VgnBeiying => "VGN / VXE keyboard",
            Self::VgnDragonfly3 => "VGN Dragonfly3 SE / Pro",
            Self::VgnRy => "VGN ryMs mouse",
            Self::VgnKeyboard => "Weisheng keyboard",
            Self::CompX => "CompX mouse",
            Self::Razer => "Razer Feature",
            Self::PageCommand => "CompX page-command",
            Self::Headset => "FF90 headset",
            Self::Keyboard20 => "MCHOSE keyboard",
            Self::MchoseQhw => "MCHOSE QHW keyboard",
            Self::MchoseMouse => "MCHOSE Feature mouse",
            Self::MchoseModern => "MCHOSE 4D mouse",
            Self::MchoseG3 => "MCHOSE G3 V2 / Pro",
            Self::MchoseReadonly => "MCHOSE read-only Feature mouse",
            Self::Nuphy => "NuPhyIO keyboard",
            Self::WeikavMax102 => "WEIKAV MAX102",
            Self::Rainy75V2 => "WOBKEY Rainy75 V2",
            Self::EndgameWe => "Endgame Gear WE",
            Self::MchoseGlw => "MCHOSE G87 V2",
            Self::MchoseK99 => "MCHOSE K99 V3",
            Self::MchoseK87s => "MCHOSE K87S",
            Self::MchoseMc => "MCHOSE MC headset",
            Self::MchoseR9 => "MCHOSE R9",
            Self::Moondrop => "MOONDROP GM01 Pro",
            Self::Edifier => "EDIFIER Halo Space",
            Self::EweadnS9 => "EWEADN S9",
            Self::EweadnS9Pro => "EWEADN S9 PRO 8K",
            Self::EweadnX23 => "EWEADN X23 Pro",
            Self::EweadnX87 => "EWEADN X87 / XINMENG M75 keyboard",
            Self::Dareu => "DAREU Jm",
            Self::DareuEm901 => "DAREU EM901 / CM610 Pro",
            Self::EightBitDo => "8BitDo Pro 3",
            Self::Flydigi => "Flydigi APEX5 / Vader 5 Pro",
            Self::GameSir => "GameSir controller",
            Self::GearHub => "GearHub Feature mouse",
            Self::G3m => "HECATE G3M PRO",
            Self::AjazzAk980 => "AJAZZ AK980 PRO",
            Self::VeekosShine60 => "Veekos Shine 60",
            Self::AulaSc580Se => "AULA SC580SE",
            Self::AulaSc580 => "AULA SC580",
            Self::Aula => "AULA SC380 PRO",
            Self::AulaHfd => "AULA HFD keyboard",
            Self::AulaHfdMechanical => "AULA HFD mechanical keyboard",
            Self::AulaV9Pro => "AULA V9Pro+",
            Self::AulaF99 => "AULA F99 MAX",
            Self::AulaF108 => "AULA F108 Pro / GANSS GS3104T-Pro",
            Self::AtkNano => "ATK / VXE NANO",
            Self::AtkHoltek => "ATK 8K Nano",
            Self::Lingbao => "Lingbao M1 Pro",
            Self::Cherry => "CHERRY keyboard",
            Self::Lofree => "Lofree HYZEN",
            Self::Nova => "SteelSeries Arctis",
            Self::Inzone => "Sony INZONE",
            Self::HyperX => "HyperX headset",
            Self::DualSense => "Sony DualSense",
            Self::XInput => "XInput",
            Self::Bluetooth => "Bluetooth",
            Self::Xiberia => "XIBERIA K06S",
            Self::FifineHt6 => "FIFINE HT6",
            Self::StandardHid => "Standard HID",
            Self::Thunderobot => "THUNDEROBOT ML903 NearLink Se",
            Self::Akg => "AKG N9 Hybrid",
            Self::LangtuT98 => "LANGTU T98",
            Self::Pulsar => "Pulsar X2 V2",
            Self::Inphic => "Inphic ZHEN",
            Self::InphicIn9 => "Inphic IN9",
            Self::Mojhon => "MOJHON GALE2",
            Self::Delux => "DELUX M900 Pro",
            Self::HecateWireless => "HECATE Wireless Receiver",
            Self::HecateG5m => "HECATE G5M Pro",
            Self::AulaG9 => "AULA G9",
            Self::AulaL9 => "AULA L9 Ultra",
            Self::MchoseA5 => "MCHOSE A5 V2 Ultra",
            Self::RazerKraken => "Razer Kraken V4",
            Self::ViaKeyboard => "VIA / QMK keyboard",
            Self::ReadonlyTable => "Read-only protocol table",
            Self::SteelSeriesMouse => "SteelSeries mouse",
            Self::CorsairMouse => "Corsair Bragi mouse",
            Self::Zowie => "ZOWIE wireless mouse",
            Self::Evo80 => "EVO80 keyboard",
            Self::SemicoKeyboard => "Semico 2.4G keyboard",
            Self::ValkyrieM3 => "Valkyrie VK M3 lite",
        }
    }

    pub fn precedes_standard(self) -> bool {
        if matches!(
            self,
            Self::Evo80
                | Self::SemicoKeyboard
                | Self::AtkHfd
                | Self::RogSpeedNova
                | Self::HjsS1V2
                | Self::NdiyN1
        ) {
            return true;
        }
        if self == Self::BarracudaX {
            return true;
        }
        if self == Self::AppleTrackpad {
            return true;
        }
        if matches!(
            self,
            Self::AulaSc580
                | Self::AulaSc580Se
                | Self::Nuphy
                | Self::Rainy75V2
                | Self::EndgameWe
                | Self::WeikavMax102
        ) {
            return true;
        }
        if matches!(self, Self::MchoseG3 | Self::MchoseReadonly) {
            return true;
        }
        if matches!(
            self,
            Self::RogKeyboard | Self::RapooVt3Pro | Self::InphicReceiver
        ) {
            return true;
        }
        if matches!(
            self,
            Self::Thunderobot
                | Self::Akg
                | Self::LangtuT98
                | Self::Pulsar
                | Self::Inphic
                | Self::InphicIn9
                | Self::Mojhon
                | Self::Delux
                | Self::HecateWireless
                | Self::HecateG5m
                | Self::AulaG9
                | Self::AulaL9
                | Self::MchoseA5
                | Self::RazerKraken
                | Self::ViaKeyboard
                | Self::SteelSeriesMouse
                | Self::CorsairMouse
                | Self::Zowie
                | Self::ValkyrieM3
                | Self::ReadonlyTable
        ) {
            return true;
        }
        if matches!(
            self,
            Self::MchoseK99
                | Self::Moondrop
                | Self::RapooLegacy
                | Self::RapooOffice
                | Self::AulaHfd
                | Self::MchoseMc
                | Self::AulaF99
                | Self::AtkNano
                | Self::EweadnX23
                | Self::EweadnX87
                | Self::Xiberia
                | Self::AtkHoltek
                | Self::FifineHt6
                | Self::MchoseK87s
                | Self::Lingbao
                | Self::AulaF108
                | Self::RapooMt560
                | Self::MchoseR9
                | Self::AulaV9Pro
                | Self::DareuEm901
                | Self::AjazzAk980
                | Self::VeekosShine60
                | Self::AulaHfdMechanical
        ) {
            return true;
        }
        matches!(
            self,
            Self::Logitech
                | Self::LogitechHeadset
                | Self::Rapoo
                | Self::Vgn
                | Self::VgnBeiying
                | Self::VgnDragonfly3
                | Self::VgnKeyboard
                | Self::CompX
                | Self::Razer
                | Self::PageCommand
                | Self::Headset
                | Self::Keyboard20
                | Self::MchoseQhw
                | Self::MchoseMouse
                | Self::MchoseModern
                | Self::VgnRy
                | Self::MchoseGlw
                | Self::Edifier
                | Self::EweadnS9
                | Self::EweadnS9Pro
                | Self::Dareu
                | Self::EightBitDo
                | Self::Flydigi
                | Self::GameSir
                | Self::GearHub
                | Self::G3m
                | Self::AjazzAk980
                | Self::Aula
                | Self::Cherry
                | Self::Lofree
                | Self::Nova
                | Self::Inzone
                | Self::HyperX
                | Self::DualSense
        )
    }

    pub fn precedes_readonly_table(self) -> bool {
        self.precedes_standard() && self != Self::ReadonlyTable
    }

    pub fn sample_lifetime(self) -> std::time::Duration {
        std::time::Duration::from_secs(match self {
            Self::Evo80
            | Self::SemicoKeyboard
            | Self::AtkHfd
            | Self::RogSpeedNova
            | Self::HjsS1V2
            | Self::NdiyN1 => 120,
            Self::BarracudaX => 600,
            Self::AppleTrackpad => 120,
            Self::AulaSc580
            | Self::AulaSc580Se
            | Self::Nuphy
            | Self::Rainy75V2
            | Self::EndgameWe
            | Self::WeikavMax102 => 120,
            Self::MchoseG3 | Self::MchoseReadonly => 120,
            Self::RogKeyboard | Self::RapooVt3Pro | Self::InphicReceiver => 120,
            Self::Thunderobot
            | Self::LangtuT98
            | Self::Pulsar
            | Self::HecateWireless
            | Self::HecateG5m => 120,
            Self::Akg | Self::RazerKraken => 180,
            Self::AulaL9
            | Self::MchoseA5
            | Self::ViaKeyboard
            | Self::SteelSeriesMouse
            | Self::CorsairMouse
            | Self::Zowie
            | Self::ValkyrieM3
            | Self::ReadonlyTable => 120,
            Self::Inphic => inphic::SAMPLE_LIFETIME.as_secs(),
            Self::InphicIn9 => inphic_in9::SAMPLE_LIFETIME.as_secs(),
            Self::Mojhon => mojhon::SAMPLE_LIFETIME.as_secs(),
            Self::Delux => delux::SAMPLE_LIFETIME.as_secs(),
            Self::AulaG9 => aula_g9::SAMPLE_LIFETIME.as_secs(),
            Self::MchoseK99
            | Self::Moondrop
            | Self::RapooLegacy
            | Self::RapooOffice
            | Self::AulaHfd
            | Self::MchoseMc
            | Self::AulaF99
            | Self::AtkNano
            | Self::EweadnX23
            | Self::EweadnX87
            | Self::Xiberia
            | Self::AtkHoltek
            | Self::FifineHt6
            | Self::MchoseK87s
            | Self::Lingbao
            | Self::AulaF108
            | Self::Rapoo
            | Self::RapooMt560
            | Self::MchoseR9
            | Self::AulaV9Pro
            | Self::DareuEm901
            | Self::AjazzAk980
            | Self::VeekosShine60
            | Self::AulaHfdMechanical => 120,
            Self::DualSense | Self::XInput => 8,
            Self::Bluetooth => 120,
            Self::Logitech | Self::LogitechHeadset => 180,
            Self::CompX => 45,
            Self::Razer
            | Self::PageCommand
            | Self::Headset
            | Self::Keyboard20
            | Self::Cherry
            | Self::Lofree
            | Self::Nova
            | Self::Inzone
            | Self::HyperX => 120,
            Self::Vgn
            | Self::VgnBeiying
            | Self::VgnDragonfly3
            | Self::VgnRy
            | Self::VgnKeyboard
            | Self::MchoseQhw
            | Self::MchoseMouse
            | Self::MchoseModern
            | Self::MchoseGlw
            | Self::Edifier
            | Self::EweadnS9
            | Self::EweadnS9Pro
            | Self::Dareu
            | Self::EightBitDo
            | Self::Flydigi
            | Self::GameSir
            | Self::GearHub
            | Self::G3m
            | Self::Aula
            | Self::StandardHid => 120,
            Self::Rog => 0,
        })
    }
}

#[derive(Clone, Debug)]
pub enum Endpoint {
    Hid(HidInterface),
    XInput {
        slot: u8,
        usb_id: Option<(u16, u16)>,
    },
}

#[derive(Clone, Debug)]
pub struct Target {
    pub key: String,
    pub name: String,
    pub family: DeviceFamily,
    pub backend: BackendId,
    pub endpoint: Endpoint,
    /// 多设备接收器内的地址，与 report ID 分开。
    pub address: u8,
    pub verified_identity: bool,
    pub battery_source: BatterySource,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BatterySource {
    #[default]
    Device,
    Windows,
    SonyMdr,
    Soundcore,
    AirPods,
}

impl Target {
    pub fn sample_lifetime(&self) -> std::time::Duration {
        match (self.backend, self.battery_source) {
            (BackendId::Bluetooth, BatterySource::SonyMdr) => sony_mdr::SAMPLE_LIFETIME,
            (BackendId::Bluetooth, BatterySource::Soundcore) => soundcore::SAMPLE_LIFETIME,
            (BackendId::Bluetooth, BatterySource::AirPods) => airpods::SAMPLE_LIFETIME,
            _ => self.backend.sample_lifetime(),
        }
    }

    pub fn hid(&self) -> Result<&HidInterface, String> {
        match &self.endpoint {
            Endpoint::Hid(interface) => Ok(interface),
            Endpoint::XInput { .. } => Err("此设备没有 HID 控制接口".into()),
        }
    }

    pub fn channel_key(&self) -> String {
        match &self.endpoint {
            Endpoint::Hid(interface) => interface.path.clone(),
            Endpoint::XInput { slot, .. } => format!("xinput:{slot}"),
        }
    }

    pub fn unverified_key(&self) -> String {
        self.hid().map_or_else(
            |_| self.key.clone(),
            |i| Self::new(self.backend, i, self.address).key,
        )
    }

    /// A device address on one control channel, independent of serial promotion.
    pub fn same_channel(&self, other: &Self) -> bool {
        if self.backend != other.backend || self.address != other.address {
            return false;
        }
        match (&self.endpoint, &other.endpoint) {
            (Endpoint::Hid(a), Endpoint::Hid(b)) if self.backend == BackendId::Razer => {
                razer::collection_group(a) == razer::collection_group(b)
            }
            (Endpoint::Hid(a), Endpoint::Hid(b)) => a.path.eq_ignore_ascii_case(&b.path),
            (Endpoint::XInput { slot: a, .. }, Endpoint::XInput { slot: b, .. }) => a == b,
            _ => false,
        }
    }

    pub fn new(backend: BackendId, interface: &HidInterface, address: u8) -> Self {
        let identity = match backend {
            BackendId::Razer => razer::collection_group(interface),
            BackendId::StandardHid | BackendId::Bluetooth | BackendId::Rog
                if !interface.serial.is_empty() =>
            {
                format!(
                    "{:04x}:{:04x}:{}",
                    interface.vendor_id, interface.product_id, interface.serial
                )
            }
            _ => interface.path.to_ascii_lowercase(),
        };
        // Backend display names may expand; existing device preferences keep their key.
        let key_prefix = match backend {
            BackendId::VgnDragonfly3 => "VGN Dragonfly3 SE",
            BackendId::Flydigi => "Flydigi APEX5",
            BackendId::EweadnX87 => "EWEADN X87 keyboard",
            BackendId::Nova => "Arctis Nova",
            BackendId::HyperX => "HyperX Alpha 2",
            BackendId::EndgameWe => "Read-only protocol table",
            _ => backend.name(),
        };
        Self {
            key: crate::device::stable_key(&format!("{key_prefix}:{identity}:{address}")),
            name: interface.product.clone(),
            family: match (interface.usage_page, interface.usage) {
                (1, 2) => DeviceFamily::Mouse,
                (1, 6) => DeviceFamily::Keyboard,
                (1, 4 | 5) => DeviceFamily::Gamepad,
                _ => crate::device::family_of(&interface.product),
            },
            backend,
            endpoint: Endpoint::Hid(interface.clone()),
            address,
            verified_identity: false,
            battery_source: BatterySource::Device,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub target: Target,
    pub battery: Option<Battery>,
    pub dpi: Dpi,
    pub polling_rate: crate::device::PollingRate,
    pub sensor_mode: crate::device::SensorMode,
    pub connected: bool,
    pub battery_at: Option<std::time::Instant>,
    /// Explicit no-battery evidence, distinct from a silent or failed query.
    pub battery_unavailable: bool,
}

impl Snapshot {
    pub fn disable_writes(&mut self) {
        self.dpi.disable_writes();
        self.polling_rate.writable = false;
        self.sensor_mode.writable = false;
    }
}

#[derive(Clone, Default)]
pub struct Poll {
    pub snapshots: Vec<Snapshot>,
    /// None 表示枚举失败，不提供拔出设备的证据。
    pub present_channels: Option<std::collections::BTreeSet<String>>,
    pub legacy_key_migrations: std::collections::BTreeMap<String, String>,
}

impl Poll {}

pub trait DeviceBackend {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String>;
    fn read(&self, api: &HidApi, target: &Target, detail: bool) -> Result<Snapshot, String>;
}
pub fn read_target(target: &Target, detail: bool) -> Result<Snapshot, String> {
    provider(target.backend).read(&HidApi::load()?, target, detail)
}

pub fn communication_group(target: &Target) -> String {
    target
        .hid()
        .map(channel::collection_group)
        .unwrap_or_else(|_| target.channel_key())
}

pub(crate) fn command_channel_lock(
    interface: &HidInterface,
) -> std::sync::Arc<std::sync::Mutex<()>> {
    channel::lock(&channel::collection_group(interface))
}

pub(crate) fn provider(backend: BackendId) -> &'static dyn DeviceBackend {
    match backend {
        BackendId::BarracudaX => &barracuda_x::BarracudaX,
        BackendId::AppleTrackpad => &apple_trackpad::AppleTrackpad,
        BackendId::Rog => &rog::Rog,
        BackendId::RogKeyboard => &rog_keyboard::RogKeyboard,
        BackendId::RapooVt3Pro => &rapoo_vt3pro::RapooVt3Pro,
        BackendId::InphicReceiver => &inphic_receiver::InphicReceiver,
        BackendId::Logitech => &logitech::Logitech,
        BackendId::LogitechHeadset => &logitech_headset::LogitechHeadset,
        BackendId::Rapoo => &rapoo::Rapoo,
        BackendId::RapooLegacy => &rapoo_legacy::RapooLegacy,
        BackendId::RapooOffice => &rapoo_office::RapooOffice,
        BackendId::RapooMt560 => &rapoo_mt560::RapooMt560,
        BackendId::Vgn => &vgn::Vgn,
        BackendId::VgnBeiying => &vgn_beiying::VgnBeiying,
        BackendId::VgnDragonfly3 => &vgn_dragonfly3::VgnDragonfly3,
        BackendId::VgnRy => &vgn_ry::VgnRy,
        BackendId::VgnKeyboard => &vgn_keyboard::VgnKeyboard,
        BackendId::CompX => &compx::CompX,
        BackendId::Razer => &razer::Razer,
        BackendId::PageCommand => &page_command::PageCommand,
        BackendId::Headset => &headset::Headset,
        BackendId::Keyboard20 => &keyboard20::Keyboard20,
        BackendId::MchoseQhw => &mchose_qhw::MchoseQhw,
        BackendId::MchoseMouse => &mchose_mouse::MchoseMouse,
        BackendId::MchoseModern => &mchose_modern::MchoseModern,
        BackendId::MchoseG3 => &mchose_g3::MchoseG3,
        BackendId::MchoseReadonly => &mchose_readonly::MchoseReadonly,
        BackendId::Nuphy => &nuphy::Nuphy,
        BackendId::WeikavMax102 => &weikav_max102::WeikavMax102,
        BackendId::Rainy75V2 => &rainy75v2::Rainy75V2,
        BackendId::EndgameWe => &endgame_we::EndgameWe,
        BackendId::MchoseGlw => &mchose_glw::MchoseGlw,
        BackendId::MchoseK99 => &mchose_k99::MchoseK99,
        BackendId::MchoseK87s => &mchose_k87s::MchoseK87s,
        BackendId::MchoseMc => &mchose_mc::MchoseMc,
        BackendId::MchoseR9 => &mchose_r9::MchoseR9,
        BackendId::Moondrop => &moondrop::Moondrop,
        BackendId::Edifier => &edifier::Edifier,
        BackendId::EweadnS9 => &eweadn::EweadnS9,
        BackendId::EweadnS9Pro => &eweadn_s9pro::EweadnS9Pro,
        BackendId::EweadnX23 => &eweadn_x23::EweadnX23,
        BackendId::EweadnX87 => &eweadn_x87::EweadnX87,
        BackendId::Dareu => &dareu::Dareu,
        BackendId::DareuEm901 => &dareu_em901::DareuEm901,
        BackendId::EightBitDo => &eightbitdo::EightBitDo,
        BackendId::Flydigi => &flydigi::Flydigi,
        BackendId::GameSir => &gamesir::GameSir,
        BackendId::GearHub => &gearhub::GearHub,
        BackendId::G3m => &g3m::G3m,
        BackendId::AjazzAk980 => &ajazz_ak980::AjazzAk980,
        BackendId::VeekosShine60 => &veekos::VeekosShine60,
        BackendId::AulaSc580Se => &aula_sc580se::AulaSc580Se,
        BackendId::AulaSc580 => &aula_sc580::AulaSc580,
        BackendId::Aula => &aula::Aula,
        BackendId::AulaHfd => &aula_hfd::AulaHfd,
        BackendId::AulaHfdMechanical => &aula_hfd_mechanical::AulaHfdMechanical,
        BackendId::AulaV9Pro => &aula_v9pro::AulaV9Pro,
        BackendId::AulaF99 => &aula_f99::AulaF99,
        BackendId::AulaF108 => &aula_f108::AulaF108,
        BackendId::AtkNano => &atk_nano::AtkNano,
        BackendId::AtkHoltek => &atk_holtek::AtkHoltek,
        BackendId::Lingbao => &lingbao::Lingbao,
        BackendId::Cherry => &cherry::Cherry,
        BackendId::Lofree => &lofree::Lofree,
        BackendId::Nova => &steelseries::Nova,
        BackendId::Inzone => &inzone::Inzone,
        BackendId::HyperX => &hyperx::HyperX,
        BackendId::LangtuT98 => &langtu::LangtuT98,
        BackendId::DualSense => &sony::DualSense,
        BackendId::XInput => unreachable!("XInput does not enumerate HID interfaces"),
        BackendId::Bluetooth => unreachable!("Bluetooth does not enumerate HID interfaces"),
        BackendId::StandardHid => &standard::StandardHid,
        BackendId::Xiberia => &xiberia::Xiberia,
        BackendId::FifineHt6 => &fifine_ht6::FifineHt6,
        BackendId::Thunderobot => &thunderobot::Thunderobot,
        BackendId::Akg => &akg::Akg,
        BackendId::Pulsar => &pulsar::Pulsar,
        BackendId::Inphic => &inphic::Inphic,
        BackendId::InphicIn9 => &inphic_in9::InphicIn9,
        BackendId::Mojhon => &mojhon::Mojhon,
        BackendId::Delux => &delux::Delux,
        BackendId::HecateWireless => &hecate_wireless::HecateWireless,
        BackendId::HecateG5m => &hecate_g5m::HecateG5m,
        BackendId::AulaG9 => &aula_g9::AulaG9,
        BackendId::AulaL9 => &aula_l9::AulaL9,
        BackendId::MchoseA5 => &mchose_a5::MchoseA5,
        BackendId::RazerKraken => &razer_kraken::RazerKraken,
        BackendId::ViaKeyboard => &via_keyboard::ViaKeyboard,
        BackendId::ReadonlyTable => &readonly_table::ReadonlyTable,
        BackendId::SteelSeriesMouse => &steelseries_mouse::SteelSeriesMouse,
        BackendId::CorsairMouse => &corsair_mouse::CorsairMouse,
        BackendId::Zowie => &zowie::Zowie,
        BackendId::Evo80 => &wireless_keyboards::Evo80,
        BackendId::SemicoKeyboard => &wireless_keyboards::SemicoKeyboard,
        BackendId::ValkyrieM3 => &valkyrie_m3::ValkyrieM3,
        BackendId::AtkHfd => &issue_devices::AtkHfd,
        BackendId::RogSpeedNova => &issue_devices::RogSpeedNova,
        BackendId::HjsS1V2 => &issue_devices::HjsS1V2,
        BackendId::NdiyN1 => &ndiy_n1::NdiyN1,
    }
}
