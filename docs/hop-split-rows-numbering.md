# Hop Split Field to Rows: numbering

Hop can add a row number when it splits one field into multiple rows. Hoppin imports both numbering modes: restart at 1 for each input row, or continue from 1 across the entire transform's output. A null input is treated as an empty string in the global-numbering mode, producing one numbered output row. A trailing delimiter produces an additional numbered empty field.

The number field must be named and must not collide with a retained input or output field. When the split field is excluded, its former name may be used for the number. The global sequence is local to one transform execution; it is not a database sequence or a persistent identifier across runs.
