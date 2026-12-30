"""The public Python API that `docs/compatibility.md` promises to keep.

`fixtures/compat/python-api.json` lists every public function, method and
property with its parameters. A name or parameter in it must stay; adding new
ones is fine (add them to the file when they are released, with
`python crates/hoppin-python/tests/test_api_compat.py`).
"""

import inspect
import json
import pathlib

import hoppin

RECORD = pathlib.Path(__file__).resolve().parents[3] / "fixtures" / "compat" / "python-api.json"


def parameters(obj):
    """`name`, `*name`, `**name` or `name=` (has a default), keyword-only after `*`."""
    try:
        signature = inspect.signature(obj)
    except (TypeError, ValueError):
        return None
    out = []
    for p in signature.parameters.values():
        if p.name == "self":
            continue
        prefix = {p.VAR_POSITIONAL: "*", p.VAR_KEYWORD: "**"}.get(p.kind, "")
        if p.kind is p.KEYWORD_ONLY and "*" not in out and not any(x.startswith("*") and not x.startswith("**") for x in out):
            out.append("*")
        out.append(prefix + p.name + ("=" if p.default is not p.empty else ""))
    return out


def surface():
    found = {}
    for name in hoppin.__all__:
        obj = getattr(hoppin, name)
        if name == "__version__":
            found[name] = None
            continue
        found[name] = None if isinstance(obj, type) else parameters(obj)
        if isinstance(obj, type):
            for member, value in inspect.getmembers(obj):
                if member.startswith("_") or (issubclass(obj, BaseException) and hasattr(BaseException, member)):
                    continue
                found[f"{name}.{member}"] = parameters(value) if callable(value) else None
    return found


def test_released_names_and_parameters_are_still_there():
    now = surface()
    for name, released in json.loads(RECORD.read_text(encoding="utf-8")).items():
        assert name in now, f"{name} was removed or renamed"
        if released is None:
            continue
        current = now[name]
        kept = [p.rstrip("=") for p in current]
        # Positional parameters keep their places.
        head = []
        for p in released:
            if p.startswith("*"):  # `*`, `*args` or `**kwargs`
                break
            head.append(p.rstrip("="))
        assert kept[: len(head)] == head, f"{name}: positional parameters changed to {current}"
        for p in released:
            assert p.rstrip("=") in kept, f"{name}: parameter `{p}` was removed or renamed"
            if p.endswith("="):
                assert p in current, f"{name}: parameter `{p}` lost its default"
        for p in current:
            required = not p.endswith("=") and not p.startswith("*")
            assert not required or p in released, f"{name}: new parameter `{p}` has no default"


if __name__ == "__main__":
    RECORD.write_text(json.dumps(surface(), indent=1, sort_keys=True) + "\n", encoding="utf-8")
