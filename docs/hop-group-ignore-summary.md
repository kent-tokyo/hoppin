# Hop Group By: ignored aggregation rows

Hop Group By can exclude rows from aggregation based on a Boolean field. Hoppin imports the field as `ignore-field`: true rows do not contribute to the aggregates, while false and NULL rows do. A group containing only excluded rows remains in the result; supported counts are zero and the other supported aggregates are NULL.

The supported aggregates are sum, average, minimum, maximum, counts, first and last with or without NULLs, and population or sample standard deviation. Other aggregates, including distinct counts and concatenation, are rejected for this mode. The setting also disables Snowflake group pushdown so it cannot bypass the exclusion behavior.

Hoppin's ordinary `group-by` groups equal keys globally and orders groups by key. Hop Group By groups consecutive rows; sort by the same group keys before grouping when migrating. This change does not remove that existing difference. Re-import previously converted definitions to replace the old filtering behavior.
