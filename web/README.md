# web/

Hoppin web UI: Svelte 5 + TypeScript + Vite. `npm run build` writes to
`crates/hoppin-server/ui-dist/`, which `hoppin-server` embeds in the binary
(`rust-embed`), so `hoppin serve` is a single file.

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
npm run build   # → crates/hoppin-server/ui-dist/
cargo build -p hoppin   # embeds the built UI (release builds; debug builds read the folder)
```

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
