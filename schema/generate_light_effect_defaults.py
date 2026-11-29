"""Refresh the shared RGB effect defaults from the Python declarations."""

import json
from pathlib import Path
from typing import get_args

from ufor.effects import EffectValue


def main() -> None:
    effects = get_args(get_args(EffectValue)[0])
    rows = [json.dumps(e().model_dump(mode='json', exclude_none=True)) for e in effects]
    destination = Path(__file__).parents[1] / 'conformance/lights/effect-defaults.json'
    destination.write_text('[\n  ' + ',\n  '.join(rows) + '\n]\n')


if __name__ == '__main__':
    main()
