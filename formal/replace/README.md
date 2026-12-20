# Period replacement verification

`formal/replace/run.sh` proves preservation of rows outside selected periods,
matching selected rows, idempotence and commutativity for disjoint replacements.
The model represents rows as a list and the commutativity theorem uses list
permutation, retaining duplicate multiplicity. The incoming rows must belong to
the selected periods and disjoint replacements must use disjoint selections.

The Rust test runs Hoppin's actual planner and executor against in-memory SQLite.
It checks repeated execution and both execution orders for eight combinations
of duplicate input and outside rows. Lean compares the SQLite result multisets
for the original table, first replacement and both replacements against the
model. This finite comparison does not prove the Rust implementation or SQL
semantics of other database engines. SQLite history records and database side
effects are outside the model.

`python3 formal/replace/mutations.py` verifies detection of an unbounded delete
and a distinct insert in a disposable checkout. It restores the modified source
after each attempt and rejects compilation errors as mutation detections.
