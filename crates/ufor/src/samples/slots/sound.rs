//! Context shared by sampler instrument, group and effective slot settings.

use super::{Slot, Trigger, invalid};
use crate::control::{Polarity, Scope};
use crate::envelfo::PreparationLimits;
use crate::error::Error;
use crate::identifier::Identifier;
use crate::samples::controls::ControlDeclaration;
use crate::samples::inheritance::ResolvedSlotSettings;
use crate::samples::processing::{Binding, EventKind, SoundSettings, SoundWire};
use crate::samples::routing::PanLaw;
use std::collections::BTreeMap;

pub(super) fn decode(
    layer: &ResolvedSlotSettings,
    controls: &BTreeMap<Identifier, ControlDeclaration>,
    limits: PreparationLimits,
) -> Result<SoundSettings, Error> {
    let text =
        serde_json::to_string(&layer.settings).map_err(|error| invalid(error.to_string()))?;
    let mut wire: SoundWire =
        serde_json::from_str(&text).map_err(|error| invalid(error.to_string()))?;
    // Python serializes an empty modulation table on every sampler layer.
    wire.omit_empty_modulation();
    let settings = wire.prepare(limits, Some(controls), true, |_| None)?;
    for stage in settings.amplitude_stage_controls() {
        for name in stage
            .duration_depths
            .keys()
            .chain(stage.target_depths.keys())
        {
            let declaration = controls.get(name).ok_or_else(|| {
                invalid(format!("Unknown envelope stage control: {}", name.as_str()))
            })?;
            if declaration.polarity() != Polarity::Unipolar {
                return Err(invalid(format!(
                    "Envelope stage control must be unipolar: {}",
                    name.as_str()
                )));
            }
        }
    }
    Ok(settings)
}

pub(super) fn validate_common(settings: &SoundSettings) -> Result<(), Error> {
    for parameter in settings.modulation().parameters() {
        let name = parameter.target().name().as_str();
        if parameter.scope() != Scope::Voice
            && (name == "processing" || name.starts_with("eq-") || name.starts_with("filter-"))
        {
            return Err(invalid("Instrument processing is per voice, before mixing"));
        }
    }
    Ok(())
}

pub(super) fn validate_layers(
    common: &SoundSettings,
    effective: &SoundSettings,
    slot: &Slot,
    pan_law: PanLaw,
) -> Result<(), Error> {
    let amplitude = if effective.envelope().is_some() {
        effective
    } else {
        common
    };
    if !amplitude.amplitude_stage_controls().is_empty() && slot.trigger != Trigger::Start {
        return Err(invalid(
            "Stage-controlled amplitude requires a note-on sampler slot",
        ));
    }
    let common_processing = common.processing();
    let slot_processing = effective.processing();
    if !common_processing.filters().is_empty()
        && !slot_processing.filters().is_empty()
        && common_processing.filter_order() != slot_processing.filter_order()
    {
        return Err(invalid("active filter chains require the same order"));
    }
    if effective
        .envelfos()
        .iter()
        .any(|(_, generator)| generator.settings().scope() != Scope::Voice)
    {
        return Err(invalid("Slot envelfos must have voice scope"));
    }
    if effective
        .modulation()
        .parameters()
        .iter()
        .any(|parameter| parameter.scope() != Scope::Voice)
    {
        return Err(invalid("Slot parameters must have voice scope"));
    }
    for settings in [common, effective] {
        let mapping = slot.mapping.note_range();
        for binding in settings.bindings() {
            if let Binding::Event(binding) = binding {
                if binding.kind() != EventKind::Key {
                    continue;
                }
                if slot.trigger == Trigger::Control {
                    return Err(invalid("Control-triggered voices have no note key"));
                }
                let source = settings
                    .modulation()
                    .sources()
                    .iter()
                    .find(|source| source.name() == binding.name())
                    .expect("validated binding source");
                if source.minimum() > *mapping.start() as f64
                    || (*mapping.end() as f64) > source.maximum()
                {
                    return Err(invalid("NoteKey source domain must cover the slot mapping"));
                }
            }
        }
    }
    pan_law.validate_sampler_spatial(common, effective)
}
