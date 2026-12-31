"""Writes decimal38.csv: values of up to 38 digits, as a Snowflake
NUMBER(38, s) holds, and what Python's decimal module gives for them.

    python3 fixtures/precision/make.py
"""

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


rows = ["id,a,b,c,p,add,sub,mul,round,even,up,down,floor,ceil,abs"]
for i in range(200):
    a, b, p = number(30, 8), number(6, 2), random.randint(-4, 8)
    # Small enough for the product to stay within 38 digits.
    c = number(20, 8)
    results = [a + b, a - b, c * b]
    results += [rounded(a, p, how) for how in
                (ROUND_HALF_UP, ROUND_HALF_EVEN, ROUND_UP, ROUND_DOWN)]
    results += [a.to_integral_value(ROUND_FLOOR), a.to_integral_value(ROUND_CEILING), abs(a)]
    rows.append(",".join([str(i), text(a), text(b), text(c), str(p)] + [text(r) for r in results]))
pathlib.Path(__file__).with_name("decimal38.csv").write_text("\n".join(rows) + "\n")
