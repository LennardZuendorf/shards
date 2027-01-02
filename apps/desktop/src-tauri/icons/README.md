# Shards app icons

`app-icon.svg` is the native icon source: the four-piece mark in its tight frame on
a dark tile with a hairline ring. The tile stays the same in every app appearance.

## Develop

Regenerate the platform assets from the repository root:

```sh
pnpm -C apps/desktop tauri icon src-tauri/icons/app-icon.svg --output src-tauri/icons --ios-color '#0C0B0A'
```

## Notes

Keep the SVG source. Do not replace generated PNG, ICNS or ICO files individually.
`public/favicon.svg` uses the small-size paths (wider gaps) with light/dark
browser-tab colors. The favicon stays untiled so it remains legible at 16 pixels.

Working on the app: [Shards desktop](../../README.md).

## Shards Preview

The macOS Preview build uses the teal play badge in `preview/app-icon.svg`.
To regenerate only its macOS bundle and window icons from the repository root:

```sh
OUT=$(mktemp -d)
pnpm -C apps/desktop tauri icon src-tauri/icons/preview/app-icon.svg --output "$OUT"
cp "$OUT/icon.icns" "$OUT/icon.png" apps/desktop/src-tauri/icons/preview/
```
