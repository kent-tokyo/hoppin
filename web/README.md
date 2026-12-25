# web/

Hoppin web UI: Svelte 5 + TypeScript + Vite. `npm run build` writes to
`crates/hoppin-server/ui-dist/`, which `hoppin-server` embeds in the binary
(`rust-embed`), so `hoppin serve` is a single file.

## Mapping joins and lookups

A `.toml` file opened from Find (not uploaded) is linked to the editor: Save and Ctrl+S write it back through `/api/allowed/file`, which rewrites the text from the canvas (hand-written comments are not kept, so the first save asks) and refuses a file changed since it was opened.

A definition that is not linked to a file is saved with `POST /api/pipeline/files/new`, which writes only where no file is yet.

The files a run wrote are listed by `GET /api/pipeline/run/{id}/outputs` and served by `.../outputs/{n}`, only for regular files under the folder with no hidden part.

The inspector for a `join` or `lookup` edits key pairs; a lookup also edits the reference columns and their output names. Connect both input steps on the canvas and set their source names in the step settings. When a `calc` step immediately follows a join or lookup, the same controls appear alongside its expression mapping and live preview. Hand-written settings that cannot be represented as string lists or tables remain in the raw settings; cross joins do not take keys.

## Develop

```sh
# terminal 1: the API on :4580
cargo run -p hoppin -- serve

# terminal 2: the UI with hot reload on :5173 (proxies /api to :4580)
cd web
npm ci
npm run dev
```

## Check and build

```sh
npm run check   # svelte-check, warnings fail
npm test        # unit tests (vitest), src/**/*.test.ts
npm run build   # → crates/hoppin-server/ui-dist/
cargo build -p hoppin   # embeds the built UI (release builds; debug builds read the folder)
```

## README screenshots

`screenshots/take.mjs` runs a sample pipeline in `target/debug/hoppin serve`
and opens a sample file, and writes the pictures in the READMEs
(`docs/images/<screen>.<language>.png`) for en, ja and zh-Hans. Run it again
when a screen changes:

```sh
npm run build && cargo build -p hoppin
npm run screenshots          # or: npm run screenshots -- en
```

It takes `HOPPIN_BIN` and `PW_CHROMIUM` like the browser tests, and needs CJK
fonts for the Japanese and Chinese pictures. The English pictures use European
sample data: the English README has no Japanese or Chinese text.

## Browser tests

`e2e/` drives the pipeline editor in Chromium against `target/debug/hoppin
serve`, started in `e2e/.work` with a sample CSV: renaming steps, TOML
download and reopen, preview, runs and workflows. CI runs them when `web/`
or `crates/hoppin-server/` changes.

```sh
npm run build && cargo build -p hoppin
npx playwright install chromium   # once
npm run e2e
```

`HOPPIN_BIN` runs another binary, `PW_CHROMIUM` another Chromium.

Without a build, `hoppin serve` still answers the API and shows a short page
saying how to build the UI.

## Layout

| Path | Role |
|---|---|
| `src/App.svelte` | Shell: top bar, language picker, screen switch |
| `src/lib/DropZone.svelte` | Empty state: drop or choose a file |
| `src/lib/Result.svelte` | Inspect result: seal, stats, preview table, reading options, issues, columns |
| `src/lib/api.ts` | API types and calls |
| `src/lib/i18n.svelte.ts` | UI strings in ja / en / zh-Hans / zh-Hant / ko |
| `src/app.css` | Tokens: colors, fonts per script, radii, motion |

Design direction and rules: [DESIGN.md](DESIGN.md).

## i18n

Every dictionary in `i18n.svelte.ts` has the same keys; a missing key fails
`npm run check`. The page sets `<html lang>` to the UI language, and the
preview table sets `lang` from the file's encoding (CP932 → `ja`, Big5 →
`zh-Hant`, ...) so Han characters get the right glyph shapes.

### Step and action search

The editor palette searches names in all five supported UI languages and the internal type name, regardless of the current display language. Enter several space-separated words to require all of them; words can come from different supported languages. Matching ignores case and character width and treats hiragana and katakana equivalently. Workflow-specific action names are searched for workflows. Search uses the supplied translations; it does not transliterate or translate arbitrary terms.
