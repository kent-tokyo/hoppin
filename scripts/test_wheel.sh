#!/usr/bin/env bash
# Install a built wheel into a new virtual environment and run it: without
# PyArrow, with it, and as an ETL run.
#   scripts/test_wheel.sh WHEEL_FOLDER VERSION [ARROW_REQUIREMENT] [NUMPY_REQUIREMENT]
set -euo pipefail
dist=$1 version=$2 arrow=${3:-pyarrow>=14} numpy=${4:-numpy}
venv=$(mktemp -d)/venv
python -m venv "$venv"
if [ -d "$venv/Scripts" ]; then py="$venv/Scripts/python"; else py="$venv/bin/python"; fi
smoke=crates/hoppin-python/tests/wheel_smoke.py
"$py" -m pip install --quiet --no-index --find-links "$dist" "hoppin==$version"
"$py" -X faulthandler "$smoke" values --version "$version"
"$py" -X faulthandler "$smoke" etl --version "$version"
"$py" -m pip install --quiet "$arrow" "$numpy" polars
"$py" -X faulthandler "$smoke" arrow --version "$version"
