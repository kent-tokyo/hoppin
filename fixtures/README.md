# fixtures/

## cjk/

Business-style CSV files in Japanese, Simplified Chinese, Traditional Chinese
and Korean, used by the CJK correctness tests
(`crates/hoppin-encoding/tests/cjk_fixtures.rs`,
`crates/hoppin-csv/tests/cjk_fixtures.rs`).

- `*.csv`: UTF-8 sources. They include the usual trouble makers:
  Shift_JIS "dame-moji" whose second byte is `\` (ソ 表 能 十 予), CP932
  NEC / IBM extensions (① ㈱ 髙 﨑), half-width katakana, Big5 characters
  ending in `\` (許 功 蓋), a 4-byte GB18030 character (𠀀), CP949-only
  Hangul (똠), quoted commas and line breaks, and a Japanese era date.
- `encoded/`: the same files in CP932, EUC-JP, GB18030, Big5, CP949, UTF-8
  with BOM and UTF-16 LE / BE, written by Python's codecs
  (`python3 fixtures/cjk/generate.py`), so the tests compare Hoppin against
  an independent implementation.

Every encoded file must decode to exactly its source (100 % value match),
be detected correctly with and without a language hint, and contain no
mojibake.

## Apache Hop

`.hpl` / `.hwf` samples for compatibility tests are planned (see ROADMAP).
