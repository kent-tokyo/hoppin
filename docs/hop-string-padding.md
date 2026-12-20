# Hop String Operations: padding

Hop String Operations can pad a company or account code on the left or right. Hoppin now preserves the entire literal padding string, including spaces, and uses Hop's UTF-16 length and padding direction. For example, padding `12` to five UTF-16 units with `ab` gives `bab12` on the left and `12aba` on the right. Empty input or an empty padding string is left unchanged.

Hoppin rejects padding that would split a UTF-16 surrogate pair and lengths above one million UTF-16 units. It also rejects variable padding text and variable padding length during import; use literal settings or review the pipeline manually. Other String Operations conversions retain their existing compatibility limitations. Re-import existing Hop definitions to use the corrected padding.
