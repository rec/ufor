"""In-memory score library resolution. Reading files is an explicit host boundary."""

from collections.abc import Iterator, Mapping
from enum import StrEnum, auto
from pathlib import PurePosixPath

from pydantic import BaseModel, Field
from reccy.checks import Outcome, Report, Result

from .base import Model
from .composition import Composition, ScoreRecord
from .envelfo import EnvelfoOrigin, EnveLFOReference, EnvelfoScore, instantiate_envelfo
from .interface import InterfaceScore, ScoreReference
from .modulation import unit_number
from .preset import PresetScore
from .score import Score
from .score_types import SCORE_ADAPTER, ScoreValue
from .selector import (
    Address,
    LibraryName,
    ScoreName,
    ScoreSelector,
    Tags,
    parse_selector,
)


class State(StrEnum):
    pending = auto()
    ready = auto()
    rejected = auto()
    blocked = auto()


class Diagnostic(Model):
    library: str
    address: str
    code: str
    message: str
    field: str | None = None
    cycle: list[str] = Field(default_factory=list)


class Entry(Model):
    library: LibraryName
    address: Address
    name: ScoreName | None = None
    tags: Tags = Field(default_factory=list)
    sha256: str | None = Field(default=None, pattern=r'^[0-9a-f]{64}$')
    score: ScoreValue | None = None
    python_class: type[Score] | None = None
    state: State = State.pending
    dependencies: dict[str, str] = Field(default_factory=dict)
    resolved: ScoreValue | None = None
    content_origin: str | None = None

    @property
    def key(self) -> str:
        return f'{self.library}:{self.address}'


class Library:
    """One explicit read's definitions, usable records and recoverable errors."""

    def __init__(
        self,
        entries: list[Entry],
        diagnostics: list[Diagnostic] | None = None,
        max_depth: int = 128,
    ) -> None:
        if (
            not isinstance(max_depth, int)
            or isinstance(max_depth, bool)
            or not 1 <= max_depth <= 160
        ):
            raise ValueError('max_depth must be an integer from 1 through 160')
        self.max_depth = max_depth
        self.entries = {e.key: e for e in entries}
        if len(self.entries) != len(entries):
            raise ValueError('duplicate library/address identity')
        self.diagnostics = list(diagnostics or [])
        self.records: dict[str, ScoreRecord] = {}
        self._depths: dict[str, int] = {}
        self._bind()
        for key in self.entries:
            self._visit(key)

    def find(self, selector: str | ScoreSelector = '') -> list[Entry]:
        query = parse_selector(selector) if isinstance(selector, str) else selector
        return [e for e in self._matches(query) if e.state == State.ready]

    def readiness(self, required: list[str]) -> Report:
        """Check required library:address keys while retaining other entry problems."""
        outcomes = {
            State.ready: Outcome.passed,
            State.pending: Outcome.unknown,
            State.blocked: Outcome.failed,
            State.rejected: Outcome.failed,
        }
        return Report(
            required=required,
            results=[
                Result(
                    key=e.key,
                    outcome=outcomes[e.state],
                    detail=f'{e.key}: score is {e.state}',
                )
                for e in self.entries.values()
            ],
        )

    def resolve(self, selector: str | ScoreSelector) -> Entry:
        entry = self._select(selector)
        if entry.state != State.ready:
            raise ValueError(f'{entry.key}: score is {entry.state}')
        return entry

    def composition(
        self,
        selector: str | ScoreSelector,
        parameters: Mapping[str, float | str] | None = None,
        *,
        max_records: int = 10000,
    ) -> Composition:
        key = self.resolve(selector).key
        return Composition(
            key,
            self._reachable(key, self.records[key]),
            parameters,
            max_records=max_records,
        )

    def _reachable(self, key: str, record: ScoreRecord) -> dict[str, ScoreRecord]:
        result = {key: record}
        pending = list(record.paths.values())
        while pending:
            child = pending.pop()
            if child not in result:
                result[child] = self.records[child]
                pending.extend(result[child].paths.values())
        return result

    def materialize(self, selector: str | ScoreSelector) -> ScoreValue:
        """Resolve a library score's Envelfo uses before consumer preparation."""
        record = self.records[self.resolve(selector).key]
        value = self._materialize_envelfos(record.score, record.paths)
        assert isinstance(value, BaseModel)
        return SCORE_ADAPTER.validate_python(value.model_dump())

    def _materialize_envelfos(self, value: object, paths: dict[str, str]) -> object:
        if isinstance(value, EnveLFOReference):
            reference = value.score
            key = (
                paths[str(reference.path)]
                if reference.path is not None
                else self.resolve(str(reference.selector)).key
            )
            target = self.records[key].score
            if not isinstance(target, EnvelfoScore):
                raise ValueError(f'{key}: Envelfo use requires a envelfo score')
            return instantiate_envelfo(
                target,
                value.parameters,
                value.scope,
                value.clock,
                EnvelfoOrigin(identity=key, sha256=self.entries[key].sha256),
                value.position_driver,
            )
        if isinstance(value, BaseModel):
            return value.model_copy(
                update={
                    name: self._materialize_envelfos(getattr(value, name), paths)
                    for name in type(value).model_fields
                }
            )
        if isinstance(value, list):
            return [self._materialize_envelfos(v, paths) for v in value]
        if isinstance(value, dict):
            return {k: self._materialize_envelfos(v, paths) for k, v in value.items()}
        return value

    def _matches(self, query: ScoreSelector) -> list[Entry]:
        if query.library and query.address and query.address.endswith(('.toml', '.py')):
            entry = self.entries.get(f'{query.library}:{query.address}')
            if entry is None:
                return []
            candidates = (entry,)
        else:
            candidates = self.entries.values()
        return [
            e for e in candidates if query.matches(e.library, e.name, e.tags, e.address)
        ]

    def _select(self, selector: str | ScoreSelector) -> Entry:
        query = parse_selector(selector) if isinstance(selector, str) else selector
        matches = self._matches(query)
        if not matches:
            raise ValueError(f'no score matches {str(query)!r}')
        if len(matches) != 1:
            raise ValueError(
                f'ambiguous selector {str(query)!r}: {[e.key for e in matches]}'
            )
        return matches[0]

    def _bind(self) -> None:
        for key, entry in self.entries.items():
            if entry.state != State.pending:
                continue
            if entry.score is None:
                self._fail(key, 'invalid', 'score declaration is missing')
                continue
            dependencies = {}
            for field, reference in references(entry.score):
                try:
                    if reference.selector is not None:
                        target = self._select(reference.selector)
                    else:
                        target_key = relative_key(
                            entry.library, entry.address, str(reference.path)
                        )
                        if target_key not in self.entries:
                            raise ValueError(f'missing score {target_key}')
                        target = self.entries[target_key]
                    if (
                        reference.sha256 is not None
                        and reference.sha256 != target.sha256
                    ):
                        raise ValueError(
                            f'ScoreReference digest mismatch: {target.key}'
                        )
                    dependencies[reference.key] = target.key
                except ValueError as error:
                    self._fail(key, 'reference', str(error), field=field)
                    break
            if self.entries[key].state == State.pending:
                self.entries[key] = entry.model_copy(
                    update={'dependencies': dependencies}
                )

    def _visit(self, root: str) -> None:
        # Keep traversal on the heap. Only a score's own dependency height
        # decides whether it fits, regardless of which caller discovered it.
        stack = [root]
        active: dict[str, Iterator[tuple[str, ScoreReference]]] = {}
        while stack:
            key = stack[-1]
            entry = self.entries[key]
            if entry.state != State.pending:
                stack.pop()
                active.pop(key, None)
                continue
            if key not in active:
                active[key] = references(entry.score)
            for field, reference in active[key]:
                target = entry.dependencies[reference.key]
                if target in active:
                    self._fail(
                        key,
                        'cycle',
                        f'circular reference through {reference.key}',
                        field=field,
                        cycle=[*stack[stack.index(target) :], target],
                    )
                    break
                if self.entries[target].state == State.pending:
                    stack.append(target)
                    break
            else:
                self._prepare(key, entry)

    def _prepare(self, key: str, entry: Entry) -> None:
        for field, reference in references(entry.score):
            target = entry.dependencies[reference.key]
            if self.entries[target].state != State.ready:
                self._fail(
                    key,
                    'dependency',
                    f'required score is unavailable: {target}',
                    state=State.blocked,
                    field=field,
                )
                return
        depth = 1 + max(
            (self._depths[target] for target in entry.dependencies.values()),
            default=0,
        )
        if depth > self.max_depth:
            self._fail(
                key,
                'depth',
                f'score dependency depth exceeds {self.max_depth}',
            )
            return
        try:
            record, origin = self._normalize(entry)
            if isinstance(record.score, InterfaceScore):
                Composition(key, self._reachable(key, record))
        except ValueError as error:
            self._fail(key, 'invalid', str(error))
            return
        self.records[key] = record
        self._depths[key] = depth
        self.entries[key] = entry.model_copy(
            update={
                'state': State.ready,
                'resolved': record.score,
                'content_origin': origin,
            }
        )

    def _normalize(self, entry: Entry) -> tuple[ScoreRecord, str]:
        assert entry.score is not None
        if isinstance(entry.score, PresetScore):
            target = self.entries[entry.dependencies[entry.score.score.key]]
            record = self.records[target.key]
            data = record.score.model_dump()
            if entry.score.parameters:
                parameters: dict[str, float] = {}
                if isinstance(record.score, EnvelfoScore):
                    if entry.score.parameters.keys() - record.score.parameters.keys():
                        raise ValueError('preset names an unknown envelfo parameter')
                    for name, value in entry.score.parameters.items():
                        contract = record.score.parameters[name]
                        value = parameters[name] = unit_number(value, contract.unit)
                        if not contract.minimum <= value <= contract.maximum:
                            raise ValueError(
                                f'preset parameter {name} is outside its range'
                            )
                    data['parameters'] = {
                        name: contract.model_dump()
                        | (
                            {'default': parameters[name]}
                            if name in entry.score.parameters
                            else {}
                        )
                        for name, contract in record.score.parameters.items()
                    }
                elif isinstance(record.score, InterfaceScore):
                    composition = Composition(
                        target.key, self._reachable(target.key, record)
                    )
                    for name, value in entry.score.parameters.items():
                        contract = composition.parameter_contract(target.key, name)
                        value = parameters[name] = unit_number(value, contract.unit)
                        if not contract.minimum <= value <= contract.maximum:
                            raise ValueError(
                                f'preset parameter {name} is outside its range'
                            )
                    data['parameters'] = [
                        p.model_dump()
                        | (
                            {'default': parameters[p.name]}
                            if p.name in entry.score.parameters
                            else {}
                        )
                        for p in record.score.parameters
                    ]
                else:
                    raise ValueError('selected score has no public parameters')
            data.update(name=entry.name, title=entry.score.title, tags=entry.tags)
            resolved = SCORE_ADAPTER.validate_python(data)
            assert target.content_origin is not None
            return (
                ScoreRecord(score=resolved, paths=record.paths, sha256=entry.sha256),
                target.content_origin,
            )
        paths = {
            f'dependency_{i}.toml': v for i, v in enumerate(entry.dependencies.values())
        }
        names = {k: f'dependency_{i}.toml' for i, k in enumerate(entry.dependencies)}
        resolved = SCORE_ADAPTER.validate_python(
            normalize_references(entry.score, names)
        )
        return (
            ScoreRecord(score=resolved, paths=paths, sha256=entry.sha256),
            entry.key,
        )

    def _fail(
        self,
        key: str,
        code: str,
        message: str,
        state: State = State.rejected,
        field: str | None = None,
        cycle: list[str] | None = None,
    ) -> None:
        entry = self.entries[key]
        self.entries[key] = entry.model_copy(update={'state': state})
        self.diagnostics.append(
            Diagnostic(
                library=entry.library,
                address=entry.address,
                code=code,
                message=message,
                field=field,
                cycle=cycle or [],
            )
        )


def references(value: object, field: str = '') -> Iterator[tuple[str, ScoreReference]]:
    if isinstance(value, ScoreReference):
        yield field, value
    elif isinstance(value, BaseModel):
        for name in type(value).model_fields:
            yield from references(
                getattr(value, name), f'{field}.{name}' if field else name
            )
    elif isinstance(value, list):
        for index, item in enumerate(value):
            yield from references(item, f'{field}[{index}]')
    elif isinstance(value, dict):
        for name in sorted(value):
            yield from references(value[name], f'{field}[{name}]')


def normalize_references(
    value: object, names: dict[str, str], serialized: object | None = None
) -> object:
    if isinstance(value, ScoreReference):
        return {'path': names[value.key], 'sha256': value.sha256}
    if isinstance(value, BaseModel):
        data = value.model_dump() if serialized is None else serialized
        assert isinstance(data, dict)
        fields = {
            field.serialization_alias or name: name
            for name, field in type(value).model_fields.items()
        }
        return {
            key: normalize_references(getattr(value, fields[key]), names, data[key])
            for key in data
        }
    if isinstance(value, list):
        return [
            normalize_references(
                v, names, serialized[i] if isinstance(serialized, list) else None
            )
            for i, v in enumerate(value)
        ]
    if isinstance(value, dict):
        return {
            k: normalize_references(
                v, names, serialized.get(k) if isinstance(serialized, dict) else None
            )
            for k, v in value.items()
        }
    return value if serialized is None else serialized


def relative_key(library: str, address: str, path: str) -> str:
    parts = list(PurePosixPath(address).parent.parts[1:])
    for component in PurePosixPath(path).parts:
        if component == '..':
            if not parts:
                raise ValueError('relative score path escapes its library')
            parts.pop()
        elif component != '.':
            parts.append(component)
    return f'{library}:/{"/".join(parts)}'
