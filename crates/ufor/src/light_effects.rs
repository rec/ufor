//! Portable RGB effect declarations used by light animations.

mod units;

use crate::error::Error;
use serde::{Deserialize, Deserializer, Serialize};
use units::*;

pub type Rgb = [u8; 3];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Family {
    Reactive,
    Events,
    Fields,
    Patterns,
    Simulations,
}

macro_rules! effects {
    ($(
        $name:ident : $family:ident {
            $($(#[$attr:meta])* $field:ident : $ty:ty = $default:expr),* $(,)?
        } $($check:ident)?
    );* $(;)?) => {
        #[derive(Clone, Debug, PartialEq, Serialize)]
        #[serde(tag = "effect", rename_all = "snake_case")]
        pub enum Effect {
            $($name($name),)*
        }

        #[derive(Deserialize)]
        #[serde(tag = "effect", rename_all = "snake_case")]
        enum Wire {
            $($name($name),)*
        }

        impl<'de> Deserialize<'de> for Effect {
            fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
                let value = match Wire::deserialize(decoder)? {
                    $(Wire::$name(value) => Self::$name(value),)*
                };
                value.validate().map_err(serde::de::Error::custom)?;
                Ok(value)
            }
        }

        impl Effect {
            pub fn family(&self) -> Family {
                match self {
                    $(Self::$name(_) => Family::$family,)*
                }
            }

            fn validate(&self) -> Result<(), Error> {
                match self {
                    $(Self::$name(_settings) => {
                        $($check(_settings)?;)?
                        Ok(())
                    },)*
                }
            }
        }

        $(
            #[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
            #[serde(default, deny_unknown_fields)]
            pub struct $name {
                $($(#[$attr])* pub $field: $ty,)*
            }

            impl Default for $name {
                fn default() -> Self {
                    Self { $($field: $default,)* }
                }
            }
        )*
    };
}

effects! {
    AudioSpectrum: Reactive {
        palette: Vec<Rgb> = vec![[255, 0, 51], [255, 178, 0], [0, 204, 255], [178, 0, 255]],
        #[serde(deserialize_with = "finite")] gain: f64 = 1.5,
        #[serde(deserialize_with = "per_second")] smoothing: f64 = 10.0
    } spectrum;
    ColorChase: Events {
        color: Rgb = RED,
        #[serde(deserialize_with = "pixel_count")] width: i64 = 1,
        #[serde(deserialize_with = "pixel_count")] start: i64 = 0,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] end: Option<i64> = None,
        #[serde(deserialize_with = "pixel_count")] step: i64 = 1
    } color_chase;
    ConfettiWithDecay: Events {
        palette: Vec<Rgb> = vec![[255, 40, 80], [255, 220, 40], [30, 220, 180], [80, 100, 255]],
        #[serde(deserialize_with = "frequency")] spawn_rate: f64 = 8.0,
        #[serde(deserialize_with = "per_second")] decay: f64 = 2.5,
        #[serde(deserialize_with = "pixel_count")] width: i64 = 1,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } confetti;
    ExpandingRipples: Events {
        palette: Vec<Rgb> = vec![[40, 120, 255], [20, 255, 180], [220, 80, 255]],
        #[serde(deserialize_with = "finite_list")] origins: Vec<f64> = vec![0.5],
        #[serde(deserialize_with = "frequency")] event_rate: f64 = 0.35,
        #[serde(deserialize_with = "pixels_per_second")] propagation_speed: f64 = 12.0,
        #[serde(deserialize_with = "pixels")] width: f64 = 1.8,
        #[serde(deserialize_with = "per_second")] decay: f64 = 0.7,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } ripples;
    FireFlies: Events {
        colors: Vec<Rgb> = vec![RED],
        #[serde(deserialize_with = "pixel_count")] width: i64 = 1,
        count: i64 = 1,
        #[serde(deserialize_with = "pixel_count")] start: i64 = 0,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] end: Option<i64> = None,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } fire_flies;
    LarsonScanner: Events {
        color: Rgb = RED,
        #[serde(deserialize_with = "pixel_count")] tail: i64 = 2,
        #[serde(deserialize_with = "pixel_count")] start: i64 = 0,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] end: Option<i64> = None,
        #[serde(deserialize_with = "pixel_count")] step: i64 = 1,
        rainbow: bool = false
    } larson;
    LightningStorm: Events {
        color: Rgb = [200, 220, 255],
        #[serde(deserialize_with = "frequency")] flash_rate: f64 = 0.35,
        maximum_burst: i64 = 4,
        #[serde(deserialize_with = "pixels")] branch_width: f64 = 5.0,
        #[serde(deserialize_with = "per_second")] afterglow: f64 = 8.0,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } lightning;
    PacketTraffic: Events {
        palette: Vec<Rgb> = vec![[50, 220, 255], [255, 70, 130], [255, 210, 50]],
        direction: Direction = Direction::Both,
        #[serde(deserialize_with = "frequency")] packet_rate: f64 = 1.2,
        #[serde(deserialize_with = "pixel_count")] minimum_length: i64 = 4,
        #[serde(deserialize_with = "pixel_count")] maximum_length: i64 = 12,
        #[serde(deserialize_with = "finite")] error_rate: f64 = 0.15,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } packet;
    PixelPingPong: Events {
        color: Rgb = WHITE,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] max_led: Option<i64> = None,
        #[serde(deserialize_with = "pixel_count")] total_pixels: i64 = 1,
        #[serde(deserialize_with = "frame_count")] fade_delay: i64 = 1
    } ping_pong;
    Pulse: Events {
        colors: Vec<Rgb> = vec![RED],
        #[serde(deserialize_with = "pixel_count")] tail: i64 = 2,
        chance: i64 = 30,
        #[serde(deserialize_with = "pixels_per_frame")] min_speed: i64 = 1,
        #[serde(deserialize_with = "pixels_per_frame")] max_speed: i64 = 5,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } pulse;
    Rain: Events {
        colors: Vec<Rgb> = vec![[70, 70, 70], [35, 35, 35], [80, 20, 20], [20, 80, 20]],
        #[serde(deserialize_with = "frequency")] rate: f64 = 10.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } rain;
    Searchlights: Events {
        colors: Vec<Rgb> = vec![[60, 179, 113], [147, 112, 219], [199, 21, 133]],
        #[serde(deserialize_with = "pixel_count")] tail: i64 = 5,
        #[serde(deserialize_with = "pixel_count")] start: i64 = 0,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] end: Option<i64> = None,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } searchlights;
    Twinkle: Events {
        colors: Vec<Rgb> = primaries(),
        density: i64 = 20,
        speed: i64 = 2,
        max_bright: i64 = 255,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } twinkle;
    WhiteTwinkle: Events {
        colors: Vec<Rgb> = vec![WHITE],
        density: i64 = 80,
        speed: i64 = 2,
        max_bright: i64 = 255,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } white_twinkle;
    Aurora: Fields {
        palette: Vec<Rgb> = vec![[20, 220, 120], [30, 100, 255], [180, 40, 255], [10, 255, 210]],
        band_count: i64 = 4,
        #[serde(deserialize_with = "finite")] softness: f64 = 0.16,
        #[serde(deserialize_with = "finite")] intensity: f64 = 0.8,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } aurora;
    CandleBank: Fields {
        color: Rgb = [255, 120, 30],
        #[serde(deserialize_with = "pixel_count")] zone_size: i64 = 8,
        #[serde(deserialize_with = "finite")] base_level: f64 = 0.55,
        #[serde(deserialize_with = "finite")] flicker: f64 = 0.18,
        #[serde(deserialize_with = "frequency")] flare_rate: f64 = 0.3,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } candle;
    ColorFade: Fields {
        colors: Vec<Rgb> = vec![RED],
        level_step: i64 = 5,
        #[serde(deserialize_with = "pixel_count")] start: i64 = 0,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] end: Option<i64> = None
    } color_fade;
    ExponentialFade: Fields {
        #[serde(deserialize_with = "finite")] ratio: f64 = 0.98,
        color: Rgb = RED
    } exponential;
    HalvesRainbow: Fields {
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] max_led: Option<i64> = None,
        center_out: bool = true,
        rainbow_inc: i64 = 4,
        #[serde(deserialize_with = "pixel_count")] step: i64 = 1
    } halves;
    Interference: Fields {
        palette: Vec<Rgb> = vec![[5, 0, 20], [200, 20, 120], [30, 220, 255]],
        #[serde(deserialize_with = "pixel_list")] wavelengths: Vec<f64> = vec![13.0, 23.0, 37.0],
        #[serde(deserialize_with = "angular_rate_list")] rates: Vec<f64> = vec![1.0, -0.63, 0.37],
        #[serde(deserialize_with = "radian_list")] phase_offsets: Vec<f64> = vec![0.0, 1.7, 3.1],
        #[serde(deserialize_with = "finite")] contrast: f64 = 1.4,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0
    } interference;
    LinearGradient: Fields {
        #[serde(deserialize_with = "finite")] start: f64 = 1.0,
        #[serde(deserialize_with = "finite")] end: f64 = 0.0,
        #[serde(deserialize_with = "finite_array")] mask: [f64; 3] = [1.0; 3]
    };
    LinearRainbow: Fields {
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] max_led: Option<i64> = None,
        individual_pixel: bool = false,
        #[serde(deserialize_with = "pixel_count")] step: i64 = 1
    } linear_rainbow;
    LogGradient: Fields {
        #[serde(deserialize_with = "finite")] start: f64 = 1.0,
        #[serde(deserialize_with = "finite")] end: f64 = 0.0,
        #[serde(deserialize_with = "finite")] base: f64 = 10.0,
        #[serde(deserialize_with = "finite_array")] mask: [f64; 3] = [1.0; 3]
    };
    OceanCurrent: Fields {
        palette: Vec<Rgb> = vec![[0, 5, 20], [0, 50, 120], [0, 170, 210], [180, 255, 255]],
        wave_count: i64 = 3,
        #[serde(deserialize_with = "frequency")] crest_rate: f64 = 0.8,
        #[serde(deserialize_with = "finite")] turbulence: f64 = 0.2,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } ocean;
    PaletteConveyor: Fields {
        palette: Vec<Rgb> = vec![[255, 0, 80], [255, 180, 0], [0, 220, 140], [30, 80, 255]],
        #[serde(deserialize_with = "pixels")] stop_spacing: f64 = 8.0,
        #[serde(deserialize_with = "per_second")] speed: f64 = 1.0,
        reverse: bool = false,
        interpolation: Interpolation = Interpolation::Smooth
    } conveyor;
    Rainbow: Fields {
        #[serde(deserialize_with = "pixel_count")] start: i64 = 0,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] end: Option<i64> = None,
        #[serde(deserialize_with = "pixel_count")] step: i64 = 1
    } rainbow;
    RainbowCycle: Fields {
        #[serde(deserialize_with = "pixel_count")] start: i64 = 0,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] end: Option<i64> = None,
        #[serde(deserialize_with = "pixel_count")] step: i64 = 1
    } rainbow_cycle;
    Wave: Fields {
        color: Rgb = RED,
        cycles: i64 = 2,
        #[serde(deserialize_with = "pixel_count")] start: i64 = 0,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] end: Option<i64> = None,
        moving: bool = false
    } wave;
    Alternates: Patterns {
        color1: Rgb = WHITE,
        color2: Rgb = [0, 0, 0],
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] max_led: Option<i64> = None
    };
    ColorFill: Patterns { color: Rgb = RED };
    ColorPattern: Patterns {
        colors: Vec<Rgb> = primaries(),
        #[serde(deserialize_with = "pixel_count")] width: i64 = 1,
        reverse: bool = false
    } color_pattern;
    ColorWipe: Patterns {
        color: Rgb = RED,
        #[serde(deserialize_with = "pixel_count")] start: i64 = 0,
        #[serde(deserialize_with = "optional_pixel_count", skip_serializing_if = "Option::is_none")] end: Option<i64> = None,
        #[serde(deserialize_with = "pixel_count")] step: i64 = 1
    } color_wipe;
    GreyCode: Patterns {
        #[serde(deserialize_with = "finite_array")] offsets: [f64; 3] = [0.0, 100.0, 200.0],
        #[serde(deserialize_with = "frame_rate_array")] speeds: [f64; 3] = [-0.01, 0.023, 0.014]
    };
    Hamiltonian: Patterns {
        #[serde(deserialize_with = "pixels_per_second")] speed: f64 = 25.0,
        n: i64 = 8,
        order: ChannelOrder = ChannelOrder::Names("rgb".into()),
        inverted: String = String::new(),
        pre_fill: bool = false
    } hamiltonian;
    SaberBlade: Patterns {
        colors: Vec<Rgb> = vec![RED],
        #[serde(deserialize_with = "pixels_per_frame")] speed: i64 = 1
    } saber;
    CellularAutomaton: Simulations {
        palette: Vec<Rgb> = vec![[0, 0, 0], [20, 40, 120], [40, 220, 180], [255, 240, 120]],
        rule: u8 = 110,
        #[serde(deserialize_with = "finite")] initial_density: f64 = 0.25,
        #[serde(deserialize_with = "frequency")] generation_rate: f64 = 10.0,
        #[serde(deserialize_with = "per_second")] history_decay: f64 = 1.8,
        boundary_mode: Boundary = Boundary::Ring,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } cellular;
    CollidingParticles: Simulations {
        palette: Vec<Rgb> = vec![[255, 50, 30], [255, 220, 40], [30, 220, 180], [80, 100, 255], [220, 50, 255]],
        particle_count: i64 = 5,
        #[serde(deserialize_with = "pixels")] radius: f64 = 1.5,
        #[serde(deserialize_with = "per_second")] trail_decay: f64 = 4.0,
        #[serde(deserialize_with = "finite")] collision_flash: f64 = 0.7,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } particles;
    FireAndEmbers: Simulations {
        palette: Vec<Rgb> = vec![[0, 0, 0], [120, 0, 0], [255, 50, 0], [255, 190, 20], [255, 255, 220]],
        #[serde(deserialize_with = "per_second")] cooling: f64 = 1.4,
        #[serde(deserialize_with = "per_second")] diffusion: f64 = 4.0,
        #[serde(deserialize_with = "frequency")] spark_rate: f64 = 12.0,
        #[serde(deserialize_with = "pixels_per_second")] wind: f64 = 3.0,
        origin: Origin = Origin::Start,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } fire;
    PartyMode: Simulations { colors: Vec<Rgb> = primaries() } party;
    RandomWalk: Simulations {
        #[serde(deserialize_with = "pixels_per_second")] speed: f64 = 10.0,
        #[serde(deserialize_with = "finite")] variance: f64 = 1.0,
        #[serde(deserialize_with = "finite_array")] bounds: [f64; 2] = [0.0, 180.0],
        #[serde(deserialize_with = "optional_finite_array", skip_serializing_if = "Option::is_none")] color: Option<[f64; 3]> = None,
        #[serde(deserialize_with = "seconds")] period: f64 = 0.0,
        pre_fill: bool = false,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } random_walk;
    Randomize: Simulations { #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None };
    ReactionDiffusionStrip: Simulations {
        palette: Vec<Rgb> = vec![[5, 0, 20], [40, 20, 130], [20, 190, 190], [240, 230, 120]],
        #[serde(deserialize_with = "finite")] activator_diffusion: f64 = 0.16,
        #[serde(deserialize_with = "finite")] inhibitor_diffusion: f64 = 0.08,
        #[serde(deserialize_with = "finite")] feed_rate: f64 = 0.035,
        #[serde(deserialize_with = "finite")] kill_rate: f64 = 0.06,
        #[serde(deserialize_with = "frequency")] steps_per_second: f64 = 80.0,
        boundary_mode: Boundary = Boundary::Ring,
        #[serde(deserialize_with = "finite")] speed: f64 = 1.0,
        #[serde(skip_serializing_if = "Option::is_none")] seed: Option<i64> = None
    } reaction;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Forward,
    Reverse,
    Both,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    Linear,
    Smooth,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Boundary {
    Bounded,
    Ring,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Start,
    End,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ChannelOrder {
    Names(String),
    Index(i64),
}

const RED: Rgb = [255, 0, 0];
const WHITE: Rgb = [255, 255, 255];

fn primaries() -> Vec<Rgb> {
    vec![RED, [0, 255, 0], [0, 0, 255]]
}

fn require(valid: bool, message: &str) -> Result<(), Error> {
    if valid {
        Ok(())
    } else {
        Err(Error::Invalid(message.into()))
    }
}

fn spectrum(v: &AudioSpectrum) -> Result<(), Error> {
    require(
        v.palette.len() >= 2 && v.gain >= 0.0 && v.smoothing >= 0.0,
        "spectrum requires two colors and nonnegative gain and smoothing",
    )
}
fn color_chase(v: &ColorChase) -> Result<(), Error> {
    require(
        v.width >= 1 && v.start >= 0 && v.step >= 1,
        "color chase requires positive width and step and nonnegative start",
    )
}
fn confetti(v: &ConfettiWithDecay) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && v.spawn_rate >= 0.0
            && v.decay > 0.0
            && v.width > 0
            && v.speed >= 0.0,
        "invalid confetti palette, spawn rate, decay, width or speed",
    )
}
fn ripples(v: &ExpandingRipples) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && !v.origins.is_empty()
            && v.origins.iter().copied().all(normalized)
            && v.event_rate >= 0.0
            && v.propagation_speed > 0.0
            && v.width > 0.0
            && v.decay > 0.0
            && v.speed >= 0.0,
        "invalid ripple palette, origin or physical settings",
    )
}
fn fire_flies(v: &FireFlies) -> Result<(), Error> {
    require(
        !v.colors.is_empty() && v.width >= 1 && v.count >= 1 && v.start >= 0,
        "invalid fire fly colors, width, count or start",
    )
}
fn larson(v: &LarsonScanner) -> Result<(), Error> {
    require(
        v.tail >= 0 && v.start >= 0 && v.step >= 1,
        "invalid scanner tail, start or step",
    )
}
fn lightning(v: &LightningStorm) -> Result<(), Error> {
    require(
        v.flash_rate > 0.0
            && v.maximum_burst > 0
            && v.branch_width > 0.0
            && v.afterglow > 0.0
            && v.speed >= 0.0,
        "invalid lightning rate, burst, branch width, afterglow or speed",
    )
}
fn packet(v: &PacketTraffic) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && v.packet_rate >= 0.0
            && v.minimum_length > 1
            && v.maximum_length >= v.minimum_length
            && normalized(v.error_rate)
            && v.speed >= 0.0,
        "invalid packet palette, rate, length range, error rate or speed",
    )
}
fn ping_pong(v: &PixelPingPong) -> Result<(), Error> {
    require(
        v.total_pixels >= 1 && v.fade_delay >= 1,
        "ping pong requires positive pixel and fade frame counts",
    )
}
fn pulse(v: &Pulse) -> Result<(), Error> {
    require(
        !v.colors.is_empty()
            && v.tail >= 0
            && (0..=100).contains(&v.chance)
            && v.min_speed >= 1
            && v.max_speed > v.min_speed,
        "invalid pulse colors, tail, chance or speed range",
    )
}
fn rain(v: &Rain) -> Result<(), Error> {
    require(
        !v.colors.is_empty() && v.rate > 0.0,
        "rain requires colors and a positive rate",
    )
}
fn searchlights(v: &Searchlights) -> Result<(), Error> {
    require(
        v.colors.len() >= 3 && v.tail >= 0 && v.start >= 0,
        "searchlights require three colors and nonnegative tail and start",
    )
}
fn twinkle(v: &Twinkle) -> Result<(), Error> {
    require(!v.colors.is_empty(), "palette must not be empty")
}
fn white_twinkle(v: &WhiteTwinkle) -> Result<(), Error> {
    require(!v.colors.is_empty(), "palette must not be empty")
}
fn aurora(v: &Aurora) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && v.band_count > 0
            && v.softness > 0.0
            && v.intensity > 0.0
            && v.speed >= 0.0,
        "invalid aurora palette, band count, softness, intensity or speed",
    )
}
fn candle(v: &CandleBank) -> Result<(), Error> {
    require(
        v.zone_size > 0
            && normalized(v.base_level)
            && normalized(v.flicker)
            && v.flare_rate >= 0.0
            && v.speed >= 0.0,
        "invalid candle zone size, base level, flicker, rate or speed",
    )
}
fn color_fade(v: &ColorFade) -> Result<(), Error> {
    require(
        !v.colors.is_empty() && v.level_step >= 1 && v.start >= 0,
        "invalid color fade palette, level step or start",
    )
}
fn exponential(v: &ExponentialFade) -> Result<(), Error> {
    require(
        (0.0..1.0).contains(&v.ratio),
        "fade ratio must be in [0, 1)",
    )
}
fn halves(v: &HalvesRainbow) -> Result<(), Error> {
    require(
        v.step >= 1 && v.rainbow_inc >= 0,
        "invalid rainbow step or increment",
    )
}
fn interference(v: &Interference) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && !v.wavelengths.is_empty()
            && v.wavelengths.len() == v.rates.len()
            && v.rates.len() == v.phase_offsets.len()
            && v.wavelengths.iter().all(|&value| value > 0.0)
            && v.contrast > 0.0
            && v.speed >= 0.0,
        "interference requires a palette, matching wave dimensions, positive wavelengths and contrast, and nonnegative speed",
    )
}
fn linear_rainbow(v: &LinearRainbow) -> Result<(), Error> {
    require(v.step >= 1, "step must be at least 1")
}
fn ocean(v: &OceanCurrent) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && v.wave_count > 0
            && v.crest_rate >= 0.0
            && v.turbulence >= 0.0
            && v.speed >= 0.0,
        "invalid ocean palette, wave count, crest rate, turbulence or speed",
    )
}
fn conveyor(v: &PaletteConveyor) -> Result<(), Error> {
    require(
        !v.palette.is_empty() && v.stop_spacing > 0.0 && v.speed >= 0.0,
        "conveyor requires a palette, positive stop spacing and nonnegative speed",
    )
}
fn rainbow(v: &Rainbow) -> Result<(), Error> {
    require(v.start >= 0 && v.step >= 1, "invalid rainbow start or step")
}
fn rainbow_cycle(v: &RainbowCycle) -> Result<(), Error> {
    require(v.start >= 0 && v.step >= 1, "invalid rainbow start or step")
}
fn wave(v: &Wave) -> Result<(), Error> {
    require(
        v.cycles >= 1 && v.start >= 0,
        "invalid wave cycles or start",
    )
}
fn color_pattern(v: &ColorPattern) -> Result<(), Error> {
    require(
        !v.colors.is_empty() && v.width >= 1,
        "color pattern requires colors and positive width",
    )
}
fn color_wipe(v: &ColorWipe) -> Result<(), Error> {
    require(v.start >= 0 && v.step >= 1, "invalid wipe start or step")
}
fn hamiltonian(v: &Hamiltonian) -> Result<(), Error> {
    let ordered = match &v.order {
        ChannelOrder::Index(index) => *index == 0,
        ChannelOrder::Names(names) => {
            let mut channels: Vec<_> = names.to_ascii_lowercase().bytes().collect();
            channels.sort_unstable();
            channels == b"bgr"
        }
    };
    require(
        v.speed >= 0.0
            && v.n > 2
            && v.n % 2 == 0
            && ordered
            && v.inverted
                .bytes()
                .all(|c| b"rgb".contains(&c.to_ascii_lowercase())),
        "invalid Hamiltonian speed, dimension or channel order",
    )
}
fn saber(v: &SaberBlade) -> Result<(), Error> {
    require(
        !v.colors.is_empty() && v.speed != 0,
        "saber requires colors and nonzero speed",
    )
}
fn cellular(v: &CellularAutomaton) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && normalized(v.initial_density)
            && v.generation_rate > 0.0
            && v.history_decay > 0.0
            && v.speed >= 0.0,
        "invalid cellular palette, density, generation rate, decay or speed",
    )
}
fn particles(v: &CollidingParticles) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && v.particle_count > 0
            && v.radius > 0.0
            && v.trail_decay > 0.0
            && v.collision_flash >= 0.0
            && v.speed >= 0.0,
        "invalid particle palette, count, radius, trail decay, flash or speed",
    )
}
fn fire(v: &FireAndEmbers) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && v.cooling > 0.0
            && v.diffusion >= 0.0
            && v.spark_rate >= 0.0
            && v.speed >= 0.0,
        "invalid ember palette, cooling, diffusion, spark rate or speed",
    )
}
fn party(v: &PartyMode) -> Result<(), Error> {
    require(!v.colors.is_empty(), "palette must not be empty")
}
fn random_walk(v: &RandomWalk) -> Result<(), Error> {
    require(
        v.speed >= 0.0
            && v.variance >= 0.0
            && v.bounds[0] < v.bounds[1]
            && v.period * v.speed != 1.0,
        "invalid random-walk speed, variance, bounds or period",
    )
}
fn reaction(v: &ReactionDiffusionStrip) -> Result<(), Error> {
    require(
        !v.palette.is_empty()
            && v.activator_diffusion > 0.0
            && v.inhibitor_diffusion > 0.0
            && v.feed_rate > 0.0
            && v.kill_rate > 0.0
            && v.steps_per_second > 0.0
            && v.speed >= 0.0,
        "invalid reaction-diffusion palette, constants or rate",
    )
}
fn normalized(value: f64) -> bool {
    (0.0..=1.0).contains(&value)
}
