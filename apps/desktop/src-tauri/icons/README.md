# Shards app icons

`app-icon.svg` is the native icon source (brand v3, mark R7.1): a basalt tile with a
hairline ring, the solid worn shard and its carnelian flake. The tile stays the
same in every app appearance.

## Develop

Regenerate the platform assets from the repository root:

```sh
pnpm -C apps/desktop tauri icon src-tauri/icons/app-icon.svg --output src-tauri/icons --ios-color '#171614'
```

## Notes

Keep the SVG source. Do not replace generated PNG, ICNS or ICO files individually.
`public/favicon.svg` uses the same two paths in the solid variant with light/dark
browser-tab colors. The favicon stays untiled so its silhouette remains legible at 16 pixels.

Working on the app: [Shards desktop](../../README.md).
