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
mod parent_control;
pub mod rainy75v2;
pub mod rapoo;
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
mod sample;
mod scheduled;
pub mod standard;
mod status_power;
pub mod steelseries;
pub mod steelseries_mouse;
pub mod thunderobot;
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

pub use crate::device::{Battery, BatteryLevel};
use crate::{device::DeviceFamily, hid::HidInterface, win32::HidApi};

// The variant order is the numeric route used by HL_BATTERY_ROUTES.
// Discovery order is independent and remains in ADDITIONAL_BACKENDS.
macro_rules! backends {
    ($($id:ident => ($name:literal, $provider:expr),)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum BackendId { $($id,)+ }

        impl BackendId {
            pub fn name(self) -> &'static str {
                match self { $(Self::$id => $name,)+ }
            }
        }

        pub(crate) fn provider(backend: BackendId) -> &'static dyn DeviceBackend {
            match backend { $(BackendId::$id => $provider,)+ }
        }
    };
}

backends! {
    AppleTrackpad => ("Apple Magic Trackpad 2", &apple_trackpad::AppleTrackpad),
    BarracudaX => ("Razer Barracuda X", &barracuda_x::BarracudaX),
    Rog => ("ROG", &rog::Rog),
    RogKeyboard => ("ROG OMNI keyboard", &rog_keyboard::RogKeyboard),
    Logitech => ("Logitech HID++", &logitech::Logitech),
    LogitechHeadset => ("Logitech G PRO X 2", &logitech_headset::LogitechHeadset),
    Rapoo => ("Rapoo nRF54L", &rapoo::Rapoo),
    RapooLegacy => ("Rapoo VT legacy", &rapoo_legacy::RapooLegacy),
    RapooOffice => ("Rapoo office mouse", &rapoo_office::RapooOffice),
    RapooMt560 => ("Rapoo MT560", &rapoo_mt560::RapooMt560),
    RapooVt3Pro => ("Rapoo VT3 PRO MAX", &rapoo_vt3pro::RapooVt3Pro),
    Vgn => ("VGN V98 Pro V3", &vgn::Vgn),
    VgnBeiying => ("VGN / VXE keyboard", &vgn_beiying::VgnBeiying),
    VgnDragonfly3 => ("VGN Dragonfly3 SE / Pro", &vgn_dragonfly3::VgnDragonfly3),
    VgnRy => ("VGN ryMs mouse", &vgn_ry::VgnRy),
    VgnKeyboard => ("Weisheng keyboard", &vgn_keyboard::VgnKeyboard),
    CompX => ("CompX mouse", &compx::CompX),
    Razer => ("Razer Feature", &razer::Razer),
    PageCommand => ("CompX page-command", &page_command::PageCommand),
    Headset => ("FF90 headset", &headset::Headset),
    Keyboard20 => ("MCHOSE keyboard", &keyboard20::Keyboard20),
    MchoseQhw => ("MCHOSE QHW keyboard", &mchose_qhw::MchoseQhw),
    MchoseMouse => ("MCHOSE Feature mouse", &mchose_mouse::MchoseMouse),
    MchoseModern => ("MCHOSE 4D mouse", &mchose_modern::MchoseModern),
    MchoseG3 => ("MCHOSE G3 V2 / Pro", &mchose_g3::MchoseG3),
    MchoseReadonly => ("MCHOSE read-only Feature mouse", &mchose_readonly::MchoseReadonly),
    Nuphy => ("NuPhyIO keyboard", &nuphy::Nuphy),
    WeikavMax102 => ("WEIKAV MAX102", &weikav_max102::WeikavMax102),
    Rainy75V2 => ("WOBKEY Rainy75 V2", &rainy75v2::Rainy75V2),
    EndgameWe => ("Endgame Gear WE", &endgame_we::EndgameWe),
    MchoseGlw => ("MCHOSE G87 V2", &mchose_glw::MchoseGlw),
    MchoseK99 => ("MCHOSE K99 V3", &mchose_k99::MchoseK99),
    MchoseK87s => ("MCHOSE K87S", &mchose_k87s::MchoseK87s),
    MchoseMc => ("MCHOSE MC headset", &mchose_mc::MchoseMc),
    MchoseR9 => ("MCHOSE R9", &mchose_r9::MchoseR9),
    Moondrop => ("MOONDROP GM01 Pro", &moondrop::Moondrop),
    Edifier => ("EDIFIER Halo Space", &edifier::Edifier),
    EweadnS9 => ("EWEADN S9", &eweadn::EweadnS9),
    EweadnS9Pro => ("EWEADN S9 PRO 8K", &eweadn_s9pro::EweadnS9Pro),
    EweadnX23 => ("EWEADN X23 Pro", &eweadn_x23::EweadnX23),
    EweadnX87 => ("EWEADN X87 / XINMENG M75 keyboard", &eweadn_x87::EweadnX87),
    Dareu => ("DAREU Jm", &dareu::Dareu),
    DareuEm901 => ("DAREU EM901 / CM610 Pro", &dareu_em901::DareuEm901),
    EightBitDo => ("8BitDo Pro 3", &eightbitdo::EightBitDo),
    Flydigi => ("Flydigi APEX5 / Vader 5 Pro", &flydigi::Flydigi),
    GameSir => ("GameSir controller", &gamesir::GameSir),
    GearHub => ("GearHub Feature mouse", &gearhub::GearHub),
    G3m => ("HECATE G3M PRO", &g3m::G3m),
    AjazzAk980 => ("AJAZZ AK980 PRO", &ajazz_ak980::AjazzAk980),
    VeekosShine60 => ("Veekos Shine 60", &veekos::VeekosShine60),
    Aula => ("AULA SC380 PRO", &aula::Aula),
    AulaSc580 => ("AULA SC580", &aula_sc580::AulaSc580),
    AulaHfd => ("AULA HFD keyboard", &aula_hfd::AulaHfd),
    AulaHfdMechanical => ("AULA HFD mechanical keyboard", &aula_hfd_mechanical::AulaHfdMechanical),
    AulaV9Pro => ("AULA V9Pro+", &aula_v9pro::AulaV9Pro),
    AulaF99 => ("AULA F99 MAX", &aula_f99::AulaF99),
    AulaF108 => ("AULA F108 Pro / GANSS GS3104T-Pro", &aula_f108::AulaF108),
    AtkNano => ("ATK / VXE NANO", &atk_nano::AtkNano),
    AtkHoltek => ("ATK 8K Nano", &atk_holtek::AtkHoltek),
    Lingbao => ("Lingbao M1 Pro", &lingbao::Lingbao),
    Cherry => ("CHERRY keyboard", &cherry::Cherry),
    Lofree => ("Lofree HYZEN", &lofree::Lofree),
    Nova => ("SteelSeries Arctis", &steelseries::Nova),
    Inzone => ("Sony INZONE", &inzone::Inzone),
    HyperX => ("HyperX headset", &hyperx::HyperX),
    DualSense => ("Sony DualSense", &sony::DualSense),
    XInput => ("XInput", unreachable!("XInput does not enumerate HID interfaces")),
    Bluetooth => ("Bluetooth", unreachable!("Bluetooth does not enumerate HID interfaces")),
    Xiberia => ("XIBERIA K06S", &xiberia::Xiberia),
    FifineHt6 => ("FIFINE HT6", &fifine_ht6::FifineHt6),
    StandardHid => ("Standard HID", &standard::StandardHid),
    Thunderobot => ("THUNDEROBOT ML903 NearLink Se", &thunderobot::Thunderobot),
    Akg => ("AKG N9 Hybrid", &akg::Akg),
    LangtuT98 => ("LANGTU T98", &langtu::LangtuT98),
    Pulsar => ("Pulsar X2 V2", &status_power::Receiver::Pulsar),
    Inphic => ("Inphic ZHEN", &inphic::Inphic),
    InphicIn9 => ("Inphic IN9", &inphic_in9::InphicIn9),
    InphicReceiver => ("Inphic B5 receiver", &inphic_receiver::InphicReceiver),
    Mojhon => ("MOJHON GALE2", &mojhon::Mojhon),
    Delux => ("DELUX M900 Pro", &delux::Delux),
    HecateWireless => ("HECATE Wireless Receiver", &status_power::Receiver::HecateWireless),
    HecateG5m => ("HECATE G5M Pro", &hecate_g5m::HecateG5m),
    AulaG9 => ("AULA G9", &aula_g9::AulaG9),
    AulaL9 => ("AULA L9 Ultra", &aula_l9::AulaL9),
    MchoseA5 => ("MCHOSE A5 V2 Ultra", &mchose_a5::MchoseA5),
    RazerKraken => ("Razer Kraken V4", &razer_kraken::RazerKraken),
    ViaKeyboard => ("VIA / QMK keyboard", &via_keyboard::ViaKeyboard),
    ReadonlyTable => ("Read-only protocol table", &readonly_table::ReadonlyTable),
    SteelSeriesMouse => ("SteelSeries mouse", &steelseries_mouse::SteelSeriesMouse),
    CorsairMouse => ("Corsair Bragi mouse", &corsair_mouse::CorsairMouse),
    Zowie => ("ZOWIE wireless mouse", &zowie::Zowie),
    Evo80 => ("EVO80 keyboard", &wireless_keyboards::Evo80),
    SemicoKeyboard => ("Semico 2.4G keyboard", &wireless_keyboards::SemicoKeyboard),
    ValkyrieM3 => ("Valkyrie VK M3 lite", &valkyrie_m3::ValkyrieM3),
    AulaSc580Se => ("AULA SC580SE", &aula_sc580se::AulaSc580Se),
    AtkHfd => ("ATK A87 Pro", &issue_devices::AtkHfd),
    RogSpeedNova => ("ROG SpeedNova 8K", &issue_devices::RogSpeedNova),
    HjsS1V2 => ("HJS S1-V2", &issue_devices::HjsS1V2),
    NdiyN1 => ("NDIY-狂牙 N1", &ndiy_n1::NdiyN1),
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
    pub fn sample_lifetime(self) -> std::time::Duration {
        std::time::Duration::from_secs(match self {
            Self::BarracudaX => 600,
            Self::Akg | Self::RazerKraken | Self::Logitech | Self::LogitechHeadset => 180,
            Self::Inphic => inphic::SAMPLE_LIFETIME.as_secs(),
            Self::InphicIn9 => inphic_in9::SAMPLE_LIFETIME.as_secs(),
            Self::Mojhon => mojhon::SAMPLE_LIFETIME.as_secs(),
            Self::Delux => delux::SAMPLE_LIFETIME.as_secs(),
            Self::AulaG9 => aula_g9::SAMPLE_LIFETIME.as_secs(),
            Self::DualSense | Self::XInput => 8,
            Self::CompX => 45,
            Self::Rog => 0,
            _ => 120,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Target {
    pub key: String,
    pub name: String,
    pub family: DeviceFamily,
    pub backend: BackendId,
    pub interface: HidInterface,
    /// 多设备接收器内的地址，与 report ID 分开。
    pub address: u8,
    pub verified_identity: bool,
}

impl Target {
    pub fn unverified_key(&self) -> String {
        Self::new(self.backend, &self.interface, self.address).key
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
            interface: interface.clone(),
            address,
            verified_identity: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub target: Target,
    pub battery: Option<Battery>,
    pub connected: bool,
    pub battery_at: Option<std::time::Instant>,
    /// Explicit no-battery evidence, distinct from a silent or failed query.
    pub battery_unavailable: bool,
}

pub trait DeviceBackend {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String>;
    fn read(&self, api: &HidApi, target: &Target) -> Result<Snapshot, String>;
}
pub fn read_target(target: &Target) -> Result<Snapshot, String> {
    provider(target.backend).read(&HidApi::load()?, target)
}

pub(crate) fn command_channel_lock(
    interface: &HidInterface,
) -> std::sync::Arc<std::sync::Mutex<()>> {
    channel::lock(&channel::collection_group(interface))
}
