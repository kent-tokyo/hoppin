# Hop Row Denormaliser: group boundaries

Hop Row Denormaliser groups **consecutive** rows, in input order. A key that reappears after another group starts a new output row; sort by group columns first when all rows with the same key should be combined. With no group fields, all input rows form one group. Hoppin imports this transform as `hop-pivot`, preserving those boundaries and input group order; the native `pivot` step continues to group the entire input.

Non-pivot fields take their values from the last row in each group, including nulls. A `COUNT_ALL` target counts matching rows even if the source value is null. `CONCAT_COMMA` uses Hop's comma separator; its handling of null values can still differ and is reported as an import warning. Hop variables `HOP_AGGREGATION_ALL_NULLS_ARE_ZERO` and `HOP_AGGREGATION_MIN_NULL_IS_VALUED` are not applied. Target formats and conversions may also need attention; check the import report and compare representative outputs before migration.

Both pivot modes may spill aggregate states to temporary files when their memory budget is exceeded. An empty input produces no output rows.
