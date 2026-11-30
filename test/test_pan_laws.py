import json
from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.samples.instrument import SampleInstrument, SampleInstrumentScore
from ufor.samples.processing import PanLaw, pan_gains, spatial_pair_start


@pytest.mark.parametrize(
    ('law', 'stereo', 'position', 'gains'),
    [
        (c['law'], c['stereo'], c['position'], c['gains'])
        for c in json.loads(Path('conformance/pan-laws.json').read_text())['cases']
    ],
)
def test_pan_laws_match_portable_examples(
    law: str, stereo: bool, position: float, gains: list[float]
) -> None:
    assert pan_gains(position, PanLaw(law), stereo=stereo) == pytest.approx(
        gains, abs=1e-14
    )


def test_pan_law_defaults_and_round_trips_per_instrument() -> None:
    raw = json.loads(Path('conformance/instrument.json').read_text())['body']
    raw.pop('pan_law')
    assert SampleInstrument.model_validate(raw).pan_law == PanLaw.native
    raw['pan_law'] = 'sfizz'
    instrument = SampleInstrument.model_validate(raw)
    assert (
        SampleInstrument.model_validate_json(instrument.model_dump_json()).pan_law
        == PanLaw.sfizz
    )
    raw['pan_law'] = 'unknown'
    with pytest.raises(ValidationError):
        SampleInstrument.model_validate(raw)


@pytest.mark.parametrize('stereo', [False, True])
def test_spatial_control_requires_an_ordered_canonical_output_pair(
    stereo: bool,
) -> None:
    pair = json.loads(Path('conformance/channel-routing.json').read_text())[
        'stereo_balance_pair' if stereo else 'mono_pan_pair'
    ]
    raw = json.loads(Path('conformance/instrument.json').read_text())
    raw['outputs'][0]['stream']['channels'] = pair['outputs']
    raw['assets'][0]['audio']['channels'] = ['left', 'right'] if stereo else ['mono']
    body = raw['body']
    slot = body['slots'][0]
    body['pan_law'] = 'sfizz'
    slot['channels'] = pair['routes']
    slot['processing']['pan'] = 0
    target = 'stereo_balance' if stereo else 'pan'
    for case in pair['cases']:
        body['settings']['processing'][target] = case['common_pan']
        slot['processing'][target] = case['slot_pan']
        score = SampleInstrumentScore.model_validate(raw)
        assert (
            spatial_pair_start(
                pair['outputs'], score.body.slots[0].channels, stereo=stereo
            )
            == 2
        )
    slot['processing'][target] = 1
    for routes in pair['rejected_routes']:
        slot['channels'] = routes
        with pytest.raises(
            ValidationError, match=f'{target} requires the canonical channel map'
        ):
            SampleInstrumentScore.model_validate(raw)


@pytest.mark.parametrize('position', [-1.01, 1.01, float('nan'), float('inf')])
def test_pan_laws_reject_out_of_range_positions(position: float) -> None:
    with pytest.raises(ValueError, match='pan position'):
        pan_gains(position, PanLaw.native, stereo=False)


@pytest.mark.parametrize('position', [-1.25, 1.25])
@pytest.mark.parametrize('stereo', [False, True])
def test_sfizz_pan_saturates_the_combined_position(
    position: float, stereo: bool
) -> None:
    raw = json.loads(Path('conformance/instrument.json').read_text())['body']
    target = 'stereo_balance' if stereo else 'pan'
    raw['settings']['processing'][target] = position / 2
    raw['slots'][0]['processing'][target] = position / 2
    with pytest.raises(ValidationError, match=f'combined {target} range'):
        SampleInstrument.model_validate(raw)
    raw['pan_law'] = 'sfizz'
    assert SampleInstrument.model_validate(raw).pan_law == PanLaw.sfizz
    endpoint = -1.0 if position < 0 else 1.0
    assert pan_gains(position, PanLaw.sfizz, stereo=stereo) == pan_gains(
        endpoint, PanLaw.sfizz, stereo=stereo
    )
