# Hop CSV Input: enclosure

Hoppin imports the `enclosure` setting of Hop CSV Input. An absent setting uses a double quote, an empty setting disables quoted fields, and a single ASCII character uses that character as the enclosure. For example, a single quote lets `'ACME, Japan'` be read as one field. Doubled enclosure characters are interpreted as a literal enclosure in the value.

In a Hoppin pipeline, `enclosure = ""` disables quoting. The setting can contain a variable resolved at execution. Non-ASCII or multiple-character enclosures stop the import or run rather than silently using a double quote. Text File Input and other Hop CSV options retain their existing behavior; differences in NULL markers, newlines, formats and malformed rows still need source-data verification.
