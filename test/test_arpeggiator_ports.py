from fractions import Fraction
from json import loads
from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.arpeggiator_ports import ArpeggiatorControl, ArpeggiatorPortBatch

CASES = loads(Path('conformance/arpeggiator/ports.json').read_text())


@pytest.mark.parametrize(
    'port,value',
    [(c['port'], c['value']) for c in CASES['controls']],
)
def test_port_controls_keep_exact_rationals(port: str, value: str) -> None:
    control = ArpeggiatorControl.model_validate({'port': port, 'value': value})
    assert control.value == Fraction(value)
    assert ArpeggiatorControl.model_validate_json(control.model_dump_json()) == control


@pytest.mark.parametrize(
    'port,value',
    [(c['port'], c['value']) for c in CASES['invalid_controls']],
)
def test_invalid_port_controls_are_rejected(port: str, value: object) -> None:
    with pytest.raises(ValidationError):
        ArpeggiatorControl.model_validate({'port': port, 'value': value})


def test_port_batch_round_trip_preserves_event_order_and_overflow() -> None:
    batch = ArpeggiatorPortBatch.model_validate(CASES['batch'])
    assert ArpeggiatorPortBatch.model_validate_json(batch.model_dump_json()) == batch
