# Move a Pentaho transformation to Hoppin

English | [日本語](pentaho-migration-tutorial.ja.md)

This tutorial moves the small transformation in [`examples/pentaho-migration`](../examples/pentaho-migration/README.md) and then lists what to do with your own files. It needs Hoppin only; run Pentaho as well if you want a reference output.

## 1. Look before converting

```sh
hoppin kettle analyze sales_report.ktr
```

`importable_with_notes` means the file converts and there are points to check. A whole folder works too: `hoppin kettle analyze --json ./project` lists every `.ktr` and `.kjb`, and child references, without writing anything.

## 2. Import and read the notes

```sh
hoppin kettle import sales_report.ktr
```

This writes `sales_report.hoppin.toml` next to the original. The notes at the top of that file say where behavior can differ: here, CSV reading (NULLs, invalid rows) and the comparison in the filter step. `${Internal.Transformation.Filename.Directory}` becomes `${HOPPIN_DIR}`, the folder of the definition.

## 3. Run and compare

```sh
hoppin run sales_report.hoppin.toml
hoppin compare-csv pentaho-output.csv out/sales_report.csv
```

Run Pentaho with the same input first and save its output under another name, because both write the same path. `compare-csv` exits with `0` for a match and `2` for differences.

## Your own project

1. Start with transformations that write only files, and copy the project for testing.
2. A step or setting without an equivalent stops the import. `hoppin kettle import --draft file.ktr` writes the parts that convert to `file.draft.toml`, so that you can write the rest by hand.
3. Database connections are not carried over. Supply the URL when you run, for example with `HOPPIN_DB_URL` or a parameter, and test against a test table.
4. Move jobs (`.kjb`) after their child transformations.

What converts is listed in [Pentaho import](pentaho.md), and what has been compared with Pentaho itself in [migration](migration.md#what-has-been-compared-with-the-real-tools).
