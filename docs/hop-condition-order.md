# Hop filter condition order

Hop evaluates the children of a composite condition from left to right. For example, `A OR B AND C` means `(A OR B) AND C` unless nested condition groups specify a different order. Hoppin now preserves this grouping when importing Filter Rows and Join Rows. `AND NOT` and `OR NOT` apply to the next condition in the same sequence, and a Hop `TRUE` condition is unconditional even without an input field.

This change addresses condition ordering and the `TRUE` function. Other compatibility limits, including unsupported Hop condition functions and differences in some NULL or type comparisons, still apply; verify representative inputs after migration.
