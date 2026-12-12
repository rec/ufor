"""Length-prefixed, deterministic sampler draws."""

from hashlib import sha256


def digest(*values: str) -> int:
    result = sha256()
    for value in values:
        encoded = value.encode()
        result.update(len(encoded).to_bytes(4, 'big'))
        result.update(encoded)
    return int.from_bytes(result.digest(), 'big')


def uniform_integer(bound: int, *values: str) -> int:
    if type(bound) is not int or not 1 <= bound <= 1 << 63:
        raise ValueError('sample draw requires a nonnegative signed 64-bit maximum')
    limit = 1 << 256
    acceptable = limit - limit % bound
    for retry in range(1 << 64):
        if (value := digest(*values, str(retry))) < acceptable:
            return value % bound
    raise ValueError('sample draw retry limit exceeded')
