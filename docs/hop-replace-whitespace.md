# Hop Replace in String: whitespace in search text

Hoppin imports the search text of Hop Replace in String exactly as written, including leading and trailing spaces and whitespace-only text. For example, a single space can be removed from an account code, or ` JP ` can be replaced without matching `JP` embedded elsewhere. This applies to literal and regular-expression searches; missing or empty search text is still rejected.

Hop uses Java regular expressions and Hoppin uses Rust regular expressions, so Unicode, word boundaries and advanced regex constructs can differ. Other existing Replace in String limitations remain. Re-import an existing Hop definition to retain its search whitespace.
