# Hop Value Mapper: whitespace in mappings

Hoppin preserves leading, trailing and whitespace-only text in Hop Value Mapper source values, target values and the default value. This lets a mapping distinguish ` X ` from `X` and retain spaces intentionally included in a mapped label.

This corrects the mapping definition; source readers can still convert empty or whitespace-only cells to NULL before the mapper sees them. Hop target types, empty-string settings and non-match behavior also have existing compatibility limitations. Check the input and output values against the original pipeline, and re-import previously converted definitions to retain their mapping whitespace.
