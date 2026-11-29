# Patched crates

Cargo uses these copies through `[patch.crates-io]` in `../Cargo.toml`. Each patch closes a difference between Blitz and Chrome that `cli/parity.ts` measured on a real page.

- `blitz-dom` 0.3.0-beta.6:
  - `query_container_size` returns the element's laid-out content box, and the container-query, subgrid and `:has()` prefs are on.
  - `resolve_settled` re-styles until container sizes stop changing, fills `subgrid` tracks from the parent grid, resolves `min-width` and `max-width` sizing keywords to pixels, and cuts overflowing `text-overflow: ellipsis` text.
  - `:popover-open` and `:modal` match the composer's `data-popover-open` and `data-modal` marks.
  - Inline SVG resolves `currentColor` as sRGB, which usvg can parse.
  - Auto table layout ignores cells' `min-width`, `max-width` and `overflow` when sizing columns, as Chrome does.
  - On Windows, Segoe UI weights that Chrome draws with the Semibold, Light or Black faces use the variable Segoe UI, and 500 is drawn as Semibold.
- `stylo` 0.24.0: the servo build parses `@container` rules and the `cq*` units when `layout.css.container-queries.enabled` is set, and parses `url()` in `filter` and `backdrop-filter`.
- `taffy` 0.16.0:
  - A flex line breaks only when it overflows by more than 1/128 px, since Chrome sums in 1/64 px fixed point.
  - A scroll container's max-content contribution to a flex container comes from its content.
- `blitz-paint` 0.3.0-beta.6:
  - Angled linear gradients centre on the background tile, not the element.
  - Native checkboxes and radios are not drawn under `appearance: none`.
  - On Windows, glyph dilation is 0.45 of the macOS amount, fitted to Chrome's ink for Segoe UI.
  - A `backdrop-filter` is emitted as its own layer, clipped to the rounded border box, ahead of the element's content. It and any `filter` with `url()` become one filter graph, with each `url(#id)` expanded into the primitives of its `<filter>` element. `src/backdrop.rs` and `src/filters.rs` in the renderer evaluate those graphs on the CPU, since vello_cpu runs neither backdrops nor multi-node filters.
- `anyrender_svg` 0.16.0: luminance masks are emulated on backends that only have alpha masks.
