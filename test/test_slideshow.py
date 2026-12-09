from json import loads
from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.slideshow import DirectorySelection, SlideshowScore, resolve_selection
from ufor.slideshow_playback import (
    PlaybackCommand,
    StillCommand,
    evaluate_slideshow,
    evaluate_still_run,
)


def test_visual_playback_matches_shared_conformance() -> None:
    path = Path(__file__).parents[1] / 'conformance/slideshow-playback.json'
    fixture = loads(path.read_text())
    base = fixture['score']['body']
    for case in fixture['cases'] + fixture['invalid_cases']:
        first, middle, last = base['items']
        body = {
            **base,
            'items': [
                {**first, **case.get('first', {})},
                {**middle, **case.get('middle', {})},
                last,
            ],
        }
        score = SlideshowScore.model_validate(
            {**fixture['score'], 'body': body}, context={'portable': True}
        )
        commands = [PlaybackCommand.model_validate(c) for c in case.get('commands', [])]
        if 'error' in case:
            with pytest.raises(ValueError, match=case['error']):
                evaluate_slideshow(score.body, commands, 0)
        else:
            actual = evaluate_slideshow(score.body, commands, case['through'])
            assert actual.model_dump(mode='json', exclude={'run'}) == case['state']
            assert actual.run.model_dump(mode='json', exclude_none=True) == {
                'events': case['events']
            }


def test_still_playback_matches_shared_run_observations_and_state() -> None:
    path = Path(__file__).parents[1] / 'conformance/slideshow-stills.json'
    fixture = loads(path.read_text())
    for case in fixture['cases']:
        body = {**fixture['score']['body'], 'run': {'events': case['observations']}}
        if 'default_advance' in case:
            body['default_advance'] = case['default_advance']
        score = SlideshowScore.model_validate(
            {**fixture['score'], 'body': body}, context={'portable': True}
        )
        commands = [StillCommand.model_validate(c) for c in case['commands']]
        actual = evaluate_still_run(score.body, commands, case['through'])
        assert actual.run == score.body.run, case['name']
        assert actual.model_dump(mode='json', exclude={'run'}) == case['state'], case[
            'name'
        ]


def test_still_playback_rejects_shared_invalid_timing_cases() -> None:
    path = Path(__file__).parents[1] / 'conformance/slideshow-stills.json'
    fixture = loads(path.read_text())
    score = SlideshowScore.model_validate(fixture['score'], context={'portable': True})
    for case in fixture['invalid_cases']:
        commands = [StillCommand.model_validate(c) for c in case['commands']]
        with pytest.raises(ValueError):
            evaluate_still_run(score.body, commands, case['through'])


def test_bulk_selection_is_sorted_and_excludes_patterns() -> None:
    selection = DirectorySelection(
        name='travel',
        directory='photos/travel',
        recursive=True,
        include=['*.jpg', '*.png'],
        exclude=['draft-*', 'duplicate.jpg'],
    )
    assert resolve_selection(
        selection,
        [
            'photos/travel/b.jpg',
            'photos/travel/a.png',
            'photos/travel/draft-x.jpg',
            'photos/travel/duplicate.jpg',
            'photos/other/a.jpg',
        ],
    ) == ['photos/travel/a.png', 'photos/travel/b.jpg']


def test_still_show_requires_accessibility_and_replayable_decisions() -> None:
    data = {
        'name': 'travel',
        'title': 'Travel',
        'timebase': {'name': 'seconds', 'rate': {'numerator': 1}},
        'body': {
            'assets': [
                {
                    'name': 'first',
                    'location': {
                        'kind': 'relative_file',
                        'path': 'photos/first.jpg',
                    },
                    'encoding': 'jpeg',
                    'content': {'byte_length': 1, 'sha256': '0' * 64},
                },
                {
                    'name': 'last',
                    'location': {
                        'kind': 'relative_file',
                        'path': 'photos/last.jpg',
                    },
                    'encoding': 'jpeg',
                    'content': {'byte_length': 1, 'sha256': '1' * 64},
                },
            ],
            'items': [
                {'name': 'first', 'asset': 'first', 'duration': 8, 'alt': 'A mountain'},
                {
                    'name': 'last',
                    'asset': 'last',
                    'duration': 12,
                    'alt': 'A map',
                    'advance': 'manual',
                },
            ],
            'transitions': [
                {
                    'outgoing': 'first',
                    'incoming': 'last',
                    'kind': 'crossfade',
                    'duration': 2,
                }
            ],
            'run': {
                'events': [
                    {'tick': 0, 'ordinal': 0, 'action': 'enter', 'item': 'first'},
                    {'tick': 9, 'ordinal': 1, 'action': 'advance', 'item': 'last'},
                ]
            },
        },
    }
    assert SlideshowScore.model_validate(data).body.run is not None
    del data['body']['items'][0]['alt']
    with pytest.raises(ValidationError):
        SlideshowScore.model_validate(data)


@pytest.mark.parametrize(
    'location',
    [
        {'kind': 'stream', 'url': 'https://example.org/live', 'transport': 'hls'},
        {
            'kind': 'python_provider',
            'module': 'visuals',
            'function': 'frame',
            'delivery': 'buffer',
        },
    ],
)
def test_slideshow_rejects_live_assets(location: dict[str, str]) -> None:
    data = {
        'name': 'show',
        'title': 'Show',
        'timebase': {'name': 'seconds', 'rate': {'numerator': 1}},
        'body': {
            'assets': [{'name': 'photo', 'location': location, 'encoding': 'jpeg'}],
            'items': [
                {'name': 'first', 'asset': 'photo', 'duration': 1, 'alt': 'Photo'}
            ],
        },
    }
    with pytest.raises(ValidationError, match='finite assets'):
        SlideshowScore.model_validate(data)


def test_video_accompaniment_and_captions_are_portable_timeline_data() -> None:
    score = SlideshowScore.model_validate_json(
        (Path(__file__).parents[1] / 'conformance/slideshow.json').read_text(),
        context={'portable': True},
    )
    assert score.body.items[0].visual_kind == 'video'
    with pytest.raises(ValueError, match='still playback requires images'):
        evaluate_still_run(score.body, [], 0)
    assert score.body.items[0].source_start == 2
    assert score.body.items[0].advance is None
    assert score.body.items[1].rotation == 90
    assert score.body.items[1].advance == 'automatic'
    assert score.body.manual_audio == 'pause'
    assert score.body.run is not None
    assert score.body.run.events[1].action == 'cue'
    candidates = [
        'photos/été/é.png',
        'photos/draft-old.jpg',
        'photos/z.jpg',
        'photos/a.jpg',
        'photos/B.jpg',
        'photos/../other/a.jpg',
        'photos/',
        '/photos/a.jpg',
    ]
    assert resolve_selection(score.body.selections[0], candidates) == [
        'photos/a.jpg',
        'photos/z.jpg',
        'photos/été/é.png',
    ]


def test_inherited_advance_is_distinct_from_explicit_automatic() -> None:
    from ufor.slideshow import Slideshow

    data = {
        'assets': [
            {
                'name': 'photo',
                'location': {'kind': 'relative_file', 'path': 'photo.jpg'},
                'encoding': 'jpeg',
                'content': {'byte_length': 1, 'sha256': '0' * 64},
            }
        ],
        'default_advance': 'cue',
        'items': [
            {
                'name': 'first',
                'asset': 'photo',
                'duration': 5,
                'alt': 'Photo',
                'cue': 'go',
            },
            {
                'name': 'second',
                'asset': 'photo',
                'duration': 5,
                'alt': 'Photo',
                'advance': 'automatic',
            },
        ],
    }
    show = Slideshow.model_validate(data)
    assert show.items[0].advance is None
    assert show.items[1].advance == 'automatic'
    assert Slideshow.model_validate(show.model_dump()) == show
    with pytest.raises(ValidationError, match='effective cue'):
        Slideshow.model_validate(data | {'default_advance': 'manual'})
    data['transitions'] = [{'outgoing': 'first', 'incoming': 'second'}] * 2
    with pytest.raises(ValidationError, match='transition pair'):
        Slideshow.model_validate(data)


def test_cut_and_caption_language_cannot_contradict_their_contracts() -> None:
    from ufor.slideshow import CaptionTrack, Transition

    with pytest.raises(ValidationError, match='cut has no duration'):
        Transition(outgoing='first', incoming='second', duration=1)
    with pytest.raises(ValidationError, match='language must match'):
        CaptionTrack(
            language='en',
            captions=[{'start': 0, 'end': 1, 'language': 'fr', 'text': 'Bonjour'}],
        )
