# Hop Sort Rows: unique keys

When Hop Sort Rows is configured to pass only unique rows, Hoppin now compares consecutive sorted rows using the configured sort keys and each key's case-sensitivity setting. For example, with case-insensitive company codes, `US` and `us` are one key; other case-sensitive keys remain distinct. The first row of each equal run is retained, although the chosen row for equal keys can depend on sorting and spill order.

Case-insensitive unique comparison currently supports ASCII text only. Non-ASCII text in those keys stops execution rather than applying a different Unicode comparison from Hop. Other keys can contain Japanese or other text. Hop locale-specific collators remain unsupported and are reported during import. Review output against the original pipeline when migrating.
