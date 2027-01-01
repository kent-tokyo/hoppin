# Made-up test data

English | [Japanese](synth.ja.md)

```console
$ hoppin synth --rows 1000 --seed 1 customers.csv customers_test.csv
customers_test.csv: 1000 made-up rows
```

For tests that must not carry the real data. Each column is made on its own:

- Numbers and `YYYY-MM-DD` / `YYYY/MM/DD` dates lie in the range seen.
- Text keeps its length and punctuation, with other letters and digits.
  Leading zeros stay, so a code stays a code.
- Empty values come about as often as in the input.
- A column without duplicates gets none, as far as its shape allows.

Column names are copied, and so are the values of columns that only hold
true/false or yes/no. `--keep-categories` also copies columns with 20 or fewer
different values; the command lists every column whose real values it wrote.

Links between columns are not kept. This is not anonymization with a
guarantee: ranges, lengths, punctuation and how often a value is empty come
from the real data, so check the file before you share it.
