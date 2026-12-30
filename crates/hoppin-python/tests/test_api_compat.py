"""The public Python API that `docs/compatibility.md` promises to keep.

`fixtures/compat/python-api.json` lists every public function, method and
property with its parameters, their default values and the annotated return
type (`-> type`, last). A name or parameter in it must stay, with the same
default and return type; adding new ones is fine (add them to the file when they are released, with
`python crates/hoppin-python/tests/test_api_compat.py`).
"""

import inspect
import json
import pathlib

import hoppin

RECORD = pathlib.Path(__file__).resolve().parents[3] / "fixtures" / "compat" / "python-api.json"


def written(value):
    """A default value or annotation as it is recorded."""
    text = value if isinstance(value, str) else repr(value)
    return text.strip("'\"") if isinstance(value, str) else text


def parameters(obj):
    """`name`, `*name`, `**name` or `name=default`, keyword-only after `*`, then
    `-> type` when the return type is annotated."""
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
        out.append(prefix + p.name + ("" if p.default is p.empty else "=" + repr(p.default)))
    if signature.return_annotation is not signature.empty:
        out.append("-> " + written(signature.return_annotation))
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
        returns = [p for p in released if p.startswith("-> ")]
        assert not returns or returns[0] in current, f"{name}: return type changed, was {returns[0]}"
        released = [p for p in released if not p.startswith("-> ")]
        current = [p for p in current if not p.startswith("-> ")]
        kept = [p.split("=")[0] for p in current]
        # Positional parameters keep their places.
        head = []
        for p in released:
            if p.startswith("*"):  # `*`, `*args` or `**kwargs`
                break
            head.append(p.split("=")[0])
        assert kept[: len(head)] == head, f"{name}: positional parameters changed to {current}"
        for p in released:
            assert p.split("=")[0] in kept, f"{name}: parameter `{p}` was removed or renamed"
            if "=" in p:
                assert p in current, f"{name}: default of `{p}` changed or was removed"
        for p in current:
            required = "=" not in p and not p.startswith("*")
            assert not required or p in released, f"{name}: new parameter `{p}` has no default"


if __name__ == "__main__":
    RECORD.write_text(json.dumps(surface(), indent=1, sort_keys=True) + "\n", encoding="utf-8")
