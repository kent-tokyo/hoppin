# Hop Metadata Injection inventory

`hop_injection_inventory.py` inventories explicit `MetaInject` mappings in a
local corpus. It records source and target hashes, transform types, attribute
keys, `target_detail` flags and source field references. It does **not** infer
whether a mapping is supported, determine the target attribute's value type,
execute a pipeline, or establish Hop compatibility. Those need separate
implementation and differential tests. Dynamic metadata must not be counted as
statically importable merely because it appears in this inventory.

```sh
python3 scripts/hop_injection_inventory.py /path/to/hop/integration-tests \
  --output /tmp/hop-injection-inventory.json
python3 -m unittest discover -s scripts/tests -p 'test_hop_injection_inventory.py' -v
```

The input should be a pinned checkout. Project home is the nearest ancestor
containing `project-config.json`; `${PROJECT_HOME}` and
`${Internal.Pipeline.Filename.Directory}` are the only variables expanded.
Other variables, remote URLs, paths escaping the corpus, missing targets,
ambiguous transform names and unreadable XML are reported, not guessed. The
XML reader is not a replacement for Hop's parser, so rejected input must be
reviewed independently. Targets reached through symlinks are also confined to
the supplied corpus. Mapping counts are occurrences, not distinct pipelines or
files that a proposed implementation would make importable.

## Fixed corpus observation

For Apache Hop commit `f7b464dbf123de6832f79dc0e53a0673066c9d51`, under
`integration-tests`, this script found 70 MetaInject transforms with 714
mapping occurrences: 369 marked `target_detail=Y` and 345 marked `N`. Two
transforms had no target filename. Two other HPL files could not be parsed by
Python's XML parser and are explicitly recorded as errors. The mapping
occurrences cover 655 distinct `(target transform type, attribute, detail)`
combinations. For example, five occurrences map `SelectValues.FIELD_NAME`
with detail `Y`; four map `RowGenerator.limit` with detail `N`. This observation
is a prioritization input, not a baseline for compatibility or execution.
