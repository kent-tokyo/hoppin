"""Writes decimal38.csv.gz: values of up to 38 digits, as a Snowflake
NUMBER(38, s) holds, and what Python's decimal module gives for them.

    python3 fixtures/precision/make.py
"""

import gzip
import pathlib
import random
from decimal import (ROUND_CEILING, ROUND_DOWN, ROUND_FLOOR, ROUND_HALF_EVEN,
                     ROUND_HALF_UP, ROUND_UP, Decimal, getcontext)

getcontext().prec = 100
random.seed(38)


def number(whole, places):
    """A number of up to `whole` digits before the point; no zero at the end."""
    w = random.randrange(10 ** random.randint(1, whole))
    s = str(w)
    n = random.randint(0, places)
    if n:
        s += "." + "".join(random.choice("0123456789") for _ in range(n - 1))
        # Halves are where the ways of rounding differ.
        s += random.choice("5555123456789")
    elif w:
        s = s.rstrip("0") or "0"
    return Decimal(random.choice(["", "-"]) + s if Decimal(s) else s)


def text(d):
    return "0" if d == 0 else format(d, "f")


def rounded(d, places, how):
    step = Decimal(1).scaleb(-places)
    return d.quantize(step, rounding=how) if -d.as_tuple().exponent > places else d


def quotient(a, b):
    """`/`: 10 places, more below 0.1 so that 10 digits are left."""
    if b == 0:
        return None
    q = a / b
    places = 10 if q == 0 else max(10, 9 - q.adjusted())
    return q.quantize(Decimal(1).scaleb(-places), rounding=ROUND_HALF_UP)


rows = ["id,a,b,c,p,add,sub,mul,div,round,even,up,down,floor,ceil,abs"]
for i in range(10_000):
    a, b, p = number(30, 8), number(6, 2), random.randint(-4, 8)
    # Small enough for the product to stay within 38 digits.
    c = number(20, 8)
    results = [a + b, a - b, c * b, quotient(c, b)]
    results += [rounded(a, p, how) for how in
                (ROUND_HALF_UP, ROUND_HALF_EVEN, ROUND_UP, ROUND_DOWN)]
    results += [a.to_integral_value(ROUND_FLOOR), a.to_integral_value(ROUND_CEILING), abs(a)]
    rows.append(",".join([str(i), text(a), text(b), text(c), str(p)] + ["" if r is None else text(r) for r in results]))
# No time in the header, so that the same rows give the same file.
data = gzip.compress(("\n".join(rows) + "\n").encode(), mtime=0)
pathlib.Path(__file__).with_name("decimal38.csv.gz").write_bytes(data)
