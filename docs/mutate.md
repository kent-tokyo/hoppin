# Testing your checks with known faults

English | [Japanese](mutate.ja.md)

A check that has never failed may not work. `hoppin mutate` writes a copy of a
CSV file with faults in it and prints what it changed:

```sh
hoppin mutate --count 5 --seed 1 sales.csv broken.csv > faults.json
hoppin compare-csv sales.csv broken.csv
```

Run the pipeline or test you rely on with `broken.csv` and see which of the
faults in `faults.json` it reports. The faults are a dropped row, a doubled
row, a number raised by one, a blanked value and a code that lost its leading
zeros, each on another row. The same seed gives the same file. For comparing
totals and changes between runs, see `reconcile` in
[reliability](generic-reliability.md) and `hoppin profile-trend`.
