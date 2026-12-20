# Hop input files in subfolders

For a Hop text, Excel, JSON, YAML or XML file input with one local folder, an optional supported file mask and “include subfolders” enabled, Hoppin imports a recursive pattern such as `data/**/*.csv`. It reads matching regular files from the root and its descendants in path order. A literal filename after `**/` also works.

Hoppin's file-mask conversion supports a subset of Hop regular expressions. Recursive exclude masks, multiple input folders and remote recursive paths are not supported by this import. Symbolic-link files and directories are skipped to avoid cycles; listing failures and an empty match set are reported instead of silently omitting files. Hop's file order may differ, so sort the rows explicitly when a later step depends on order. Files read together must have compatible schemas.

The recursive input pattern uses `**` as the complete penultimate path component. Without a mask, it reads all regular files recursively; a directly named file remains a single-file input.
