# Hop Number Range

Hoppin imports Hop's Number Range transform as a calculated column. It can classify amounts into reporting bands while retaining the original input columns. A rule matches when its lower bound is less than or equal to the input and the input is less than its upper bound. All matching labels are joined with commas in rule order; the configured fallback is used for a null input or when no nonempty result is produced. Empty bounds use `-Double.MAX_VALUE` and `Double.MAX_VALUE`, as Hop does.

Hop converts values to Java doubles before comparison. Hoppin follows this behavior, including floating-point rounding: for example, integers above 2^53 may no longer be distinguishable. Do not use this transform where exact decimal boundary decisions are required without checking the results. String-to-number conversion can differ from Hop's field-specific number formats; validate those inputs and convert them explicitly where needed.

Use a new output field name. Hoppin's calculated column replaces an existing field with the same name, whereas Hop appends a field. Import rejects an output name equal to the input name and warns that the output must be new. Invalid numeric bounds are rejected. Up to 1,000 rules are supported.
