# Web UI design direction

Written with [unslop](https://github.com/heydamir/unslop) by Damir Sokolovsky
([@heydamir](https://x.com/heydamir)), CC BY 4.0. The rules below adapt its
passes and token values to Hoppin.

## Direction

- **Product.** A local tool that shows exactly how Hoppin reads business CSV
  files in any CJK encoding, before they are loaded into Snowflake.
- **Character.** Exact, calm, ledger-like.
- **World.** Business forms and ledgers: ruled sheets of 売上明細表, figures in
  columns, seal ink.
- **Moments.** The preview table (the file as Hoppin reads it, figures
  right-aligned in tabular numerals, each column's type under its name) and
  the specimen of encodings on the empty screen, each word set in its own
  script.
- **Signature.** The seal: a vermilion stamp that says how the file was read
  (`Shift_JIS (CP932)`, `確実`). Dashed when the guess is uncertain. Used only
  for the encoding verdict.

## Rules

- Neutrals: graphite ramp (light and dark), three text roles. One accent,
  vermilion `#b5412a` (`#e07a5f` on dark), for the primary action, the seal
  and the drop target. Errors use their own red, warnings amber.
- Type: IBM Plex Sans for Latin, IBM Plex Mono for figures and meta, and a
  system family drawn for each script (Hiragino / Yu Gothic, PingFang /
  Microsoft YaHei, PingFang TC / Microsoft JhengHei, Apple SD Gothic Neo /
  Malgun Gothic). CJK fonts are not bundled to keep the binary small.
- `lang` is always set: on `<html>` from the UI language, on the preview from
  the file's encoding. Korean uses `word-break: keep-all`, Japanese and
  Chinese `line-break: strict`. No italic.
- 4px spacing grid; radii 8 (controls), 12 (cards), 16 (panels).
- Icons: lucide, 16 to 18px, stroke 1.5, text colors only. No emoji.
- Copy: labels without trailing periods, full sentences keep `。`. Japanese and
  Traditional Chinese quote with 「」, Simplified Chinese with “”.
- Motion: one entrance (fade and rise 8px) for the result, color transitions
  of 150ms, `cubic-bezier(0.22, 1, 0.36, 1)`. Nothing loops.
